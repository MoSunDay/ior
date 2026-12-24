//! Analytical Signed-Distance-Field (SDF) 2D vector primitives and liquid-glass
//! surface rasterizer (pure Rust, zero external crates, zero `unsafe`).

use crate::canvas::{blend_px, Canvas, RectF};
use crate::color::{
    blend_premul_u8, exp_neg_lookup, exp_neg_lut, lerp_color, pack_premul, with_alpha, Color,
};

/// Signed distance from `(px, py)` (relative to center) to a rounded box with
/// half-extents `(hx, hy)` and corner radius `r`. Negative inside, positive outside.
#[inline]
pub fn sd_rounded_box(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let r = r.clamp(0.0, hx.min(hy));
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    let outside = (ox * ox + oy * oy).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

/// Smooth analytical AA coverage from signed distance `d` in physical pixels.
#[inline]
pub fn sdf_cov(d_px: f32) -> f32 {
    (0.5 - d_px).clamp(0.0, 1.0)
}

/// Maps a logical bounding rect into clamped physical pixel bounds `(x0, y0, x1, y1)`.
fn phys_bounds(canvas: &Canvas, r: RectF, pad_logical: f32) -> (u32, u32, u32, u32) {
    let s = canvas.scale;
    let x0 = ((r.x - pad_logical) * s).floor().max(0.0) as u32;
    let y0 = ((r.y - pad_logical) * s).floor().max(0.0) as u32;
    let x1 = ((r.x + r.w + pad_logical) * s)
        .ceil()
        .clamp(0.0, canvas.width as f32) as u32;
    let y1 = ((r.y + r.h + pad_logical) * s)
        .ceil()
        .clamp(0.0, canvas.height as f32) as u32;
    (x0, y0, x1, y1)
}

/// Fills an anti-aliased rounded rectangle with a solid straight color.
pub fn fill_rounded_rect(canvas: &mut Canvas, r: RectF, radius: f32, color: Color) {
    fill_rounded_rect_vgrad(canvas, r, radius, color, color);
}

/// Fills an anti-aliased rounded rectangle with a vertical gradient plus an
/// optional top-edge liquid specular sheen inside the exact same SDF contour.
pub fn fill_rounded_rect_glass(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    top: Color,
    bottom: Color,
    sheen: Color,
) {
    if r.w <= 0.0 || r.h <= 0.0 || (top.a <= 0.0002 && bottom.a <= 0.0002) {
        return;
    }
    let s = canvas.scale;
    let cx = (r.x + r.w * 0.5) * s;
    let cy = (r.y + r.h * 0.5) * s;
    let hx = r.w * 0.5 * s;
    let hy = r.h * 0.5 * s;
    let rp = radius * s;
    let top_y = r.y * s;
    let inv_h = 1.0 / (r.h * s).max(1.0);
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    let inner_x0 = (cx - (hx - rp - 1.5).max(0.0)).ceil().max(x0 as f32) as u32;
    let inner_x1 = (cx + (hx - rp - 1.5).max(0.0)).floor().min(x1 as f32) as u32;
    let inner_y = (hy - rp - 1.5).max(0.0);
    let cw = canvas.width as usize;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let t = ((fy - top_y) * inv_h).clamp(0.0, 1.0);
        let mut row_color = lerp_color(top, bottom, t);
        if sheen.a > 0.001 && t < 0.48 {
            let k = (1.0 - t / 0.48).powi(2) * sheen.a;
            row_color = lerp_color(
                row_color,
                Color {
                    a: row_color.a,
                    ..sheen
                },
                k,
            );
        }
        if row_color.a <= 0.0002 {
            continue;
        }
        let dy = fy - cy;
        let flat_row = dy.abs() < inner_y && inner_x1 > inner_x0;
        let row_off = (py as usize) * cw;
        let sa = row_color.a.clamp(0.0, 1.0);
        let sa8 = (sa * 255.0 + 0.5) as u32;
        let sr8 = (row_color.r.clamp(0.0, 1.0) * sa * 255.0 + 0.5) as u32;
        let sg8 = (row_color.g.clamp(0.0, 1.0) * sa * 255.0 + 0.5) as u32;
        let sb8 = (row_color.b.clamp(0.0, 1.0) * sa * 255.0 + 0.5) as u32;
        let packed_full =
            (sa8.min(255) << 24) | (sr8.min(sa8) << 16) | (sg8.min(sa8) << 8) | sb8.min(sa8);
        let row = &mut canvas.pixels[row_off..row_off + cw];
        if flat_row {
            for px in (x0..inner_x0).chain(inner_x1..x1) {
                let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
                if cov > 0.0002 {
                    let a8 = (sa * cov * 255.0 + 0.5) as u32;
                    row[px as usize] = blend_premul_u8(
                        row[px as usize],
                        (sr8 as f32 * cov + 0.5) as u32,
                        (sg8 as f32 * cov + 0.5) as u32,
                        (sb8 as f32 * cov + 0.5) as u32,
                        a8,
                    );
                }
            }
            for dst in &mut row[inner_x0 as usize..inner_x1 as usize] {
                if *dst == 0 || sa8 >= 255 {
                    *dst = packed_full;
                } else {
                    *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
                }
            }
        } else {
            for px in x0..x1 {
                let cov = sdf_cov(sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp));
                if cov > 0.0002 {
                    let a8 = (sa * cov * 255.0 + 0.5) as u32;
                    row[px as usize] = blend_premul_u8(
                        row[px as usize],
                        (sr8 as f32 * cov + 0.5) as u32,
                        (sg8 as f32 * cov + 0.5) as u32,
                        (sb8 as f32 * cov + 0.5) as u32,
                        a8,
                    );
                }
            }
        }
    }
}

/// Fills an anti-aliased rounded rectangle with a vertical linear gradient.
pub fn fill_rounded_rect_vgrad(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    top: Color,
    bottom: Color,
) {
    fill_rounded_rect_glass(
        canvas,
        r,
        radius,
        top,
        bottom,
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        },
    );
}

/// Fills an anti-aliased rounded rectangle with a diagonal gradient (`tl` -> `br`).
pub fn fill_rounded_rect_diag(canvas: &mut Canvas, r: RectF, radius: f32, tl: Color, br: Color) {
    if r.w <= 0.0 || r.h <= 0.0 || (tl.a <= 0.0002 && br.a <= 0.0002) {
        return;
    }
    let s = canvas.scale;
    let (cx, cy) = ((r.x + r.w * 0.5) * s, (r.y + r.h * 0.5) * s);
    let (hx, hy, rp) = (r.w * 0.5 * s, r.h * 0.5 * s, radius * s);
    let (left_x, top_y, inv_span) = (r.x * s, r.y * s, 1.0 / ((r.w + r.h) * s).max(1.0));
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let (dy, y_part) = (fy - cy, fy - top_y);
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let cov = sdf_cov(sd_rounded_box(fx - cx, dy, hx, hy, rp));
            if cov > 0.0002 {
                let t = ((fx - left_x + y_part) * inv_span).clamp(0.0, 1.0);
                blend_px(canvas, px, py, lerp_color(tl, br, t), cov);
            }
        }
    }
}

/// Strokes an anti-aliased rounded rectangle border with a vertical gradient.
pub fn stroke_rounded_rect_vgrad(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    stroke_width: f32,
    top: Color,
    bottom: Color,
) {
    if r.w <= 0.0 || r.h <= 0.0 || stroke_width <= 0.0 {
        return;
    }
    let s = canvas.scale;
    let inset = stroke_width * 0.5;
    let (cx, cy) = ((r.x + r.w * 0.5) * s, (r.y + r.h * 0.5) * s);
    let (hx, hy) = (
        (r.w * 0.5 - inset).max(0.5) * s,
        (r.h * 0.5 - inset).max(0.5) * s,
    );
    let (rp, half_w) = (
        (radius - inset).max(0.0) * s,
        (stroke_width * 0.5 * s).max(0.45),
    );
    let (top_y, inv_h) = (r.y * s, 1.0 / (r.h * s).max(1.0));
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, stroke_width + 1.5);
    // Skip empty interior columns on middle rows (cuts stroke work by ~90%).
    let skip_inner_y = hy - rp - half_w - 2.0;
    let skip_x0 = (cx - (hx - half_w - 2.0)).ceil().max(x0 as f32) as u32;
    let skip_x1 = (cx + (hx - half_w - 2.0)).floor().min(x1 as f32) as u32;
    let cw = canvas.width as usize;
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let row_color = lerp_color(top, bottom, ((fy - top_y) * inv_h).clamp(0.0, 1.0));
        let row_a = row_color.a.clamp(0.0, 1.0);
        if row_a <= 0.0002 {
            continue;
        }
        let cr = row_color.r.clamp(0.0, 1.0);
        let cg = row_color.g.clamp(0.0, 1.0);
        let cb = row_color.b.clamp(0.0, 1.0);
        let sa_scale = row_a * 255.0;
        let dy = fy - cy;
        let mid_row = dy.abs() < skip_inner_y && skip_x1 > skip_x0;
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];
        let mut px = x0;
        while px < x1 {
            if mid_row && px == skip_x0 {
                px = skip_x1;
                continue;
            }
            let d = sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp).abs() - half_w;
            let cov = sdf_cov(d);
            if cov > 0.0002 {
                let s255 = sa_scale * cov;
                let sa8 = (s255 + 0.5) as u32;
                let sr8 = (cr * s255 + 0.5) as u32;
                let sg8 = (cg * s255 + 0.5) as u32;
                let sb8 = (cb * s255 + 0.5) as u32;
                row[px as usize] = blend_premul_u8(row[px as usize], sr8, sg8, sb8, sa8);
            }
            px += 1;
        }
    }
}

/// Draws a silky analytical soft drop shadow via Gaussian falloff over the box SDF.
pub fn draw_drop_shadow(
    canvas: &mut Canvas,
    r: RectF,
    radius: f32,
    offset_y: f32,
    blur: f32,
    color: Color,
) {
    if blur <= 0.25 || color.a <= 0.0002 || r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let s = canvas.scale;
    let shifted = RectF {
        y: r.y + offset_y,
        ..r
    };
    let (cx, cy) = (
        (shifted.x + shifted.w * 0.5) * s,
        (shifted.y + shifted.h * 0.5) * s,
    );
    let (hx, hy, rp) = (shifted.w * 0.5 * s, shifted.h * 0.5 * s, radius * s);
    let sigma = (blur * 0.52 * s).max(0.75);
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);
    let (x0, y0, x1, y1) = phys_bounds(canvas, shifted, blur * 1.45);
    let exp_lut = exp_neg_lut();
    let cr = color.r.clamp(0.0, 1.0);
    let cg = color.g.clamp(0.0, 1.0);
    let cb = color.b.clamp(0.0, 1.0);
    let ca = color.a.clamp(0.0, 1.0);
    // Flat interior of the caster box: skip `sd_rounded_box` + LUT where the
    // shadow sits cleanly behind the near-opaque card body.
    let card_cx = (r.x + r.w * 0.5) * s;
    let card_cy = (r.y + r.h * 0.5) * s;
    let card_in_x = (r.w * 0.5 * s - rp - 1.5).max(0.0);
    let card_in_y = (r.h * 0.5 * s - rp - 1.5).max(0.0);
    let skip_x0 = (card_cx - card_in_x).ceil().max(x0 as f32) as u32;
    let skip_x1 = (card_cx + card_in_x).floor().min(x1 as f32) as u32;
    // Straight horizontal top/bottom shadow apron: `sd_rounded_box` depends ONLY
    // on `dy` whenever `|px + 0.5 - cx| <= hx - rp`, letting us compute falloff
    // once per row across ~85% of the card width!
    let flat_half_x = (hx - rp).max(0.0);
    let flat_x0 = (cx - flat_half_x).ceil().max(x0 as f32) as u32;
    let flat_x1 = (cx + flat_half_x).floor().min(x1 as f32) as u32;
    // Straight vertical left/right shadow aprons: when `|dy| <= hy - rp`,
    // `sd_rounded_box` depends ONLY on `dx`, so precompute side falloff once
    // instead of running `sd_rounded_box` + `exp_neg_lookup` per row!
    let flat_half_y = (hy - rp).max(0.0);
    let cw = canvas.width as usize;

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let dy = fy - cy;
        let inside_card_y = (fy - card_cy).abs() < card_in_y && skip_x1 > skip_x0;
        let row_off = (py as usize) * cw;

        if !inside_card_y && flat_x1 > flat_x0 {
            let row_d = dy.abs() - hy;
            let row_falloff = if row_d <= 0.0 {
                0.85
            } else {
                0.85 * exp_neg_lookup(exp_lut, row_d * row_d * inv_two_sigma2)
            };
            if row_falloff > 0.003 {
                let sa = (ca * row_falloff).clamp(0.0, 1.0);
                let sa8 = (sa * 255.0 + 0.5) as u32;
                let sr8 = (cr * sa * 255.0 + 0.5) as u32;
                let sg8 = (cg * sa * 255.0 + 0.5) as u32;
                let sb8 = (cb * sa * 255.0 + 0.5) as u32;
                let packed_zero = pack_premul(Color {
                    r: cr,
                    g: cg,
                    b: cb,
                    a: sa,
                });
                let span =
                    &mut canvas.pixels[row_off + flat_x0 as usize..row_off + flat_x1 as usize];
                if span.first().copied() == Some(0) && span.last().copied() == Some(0) {
                    for dst in span.iter_mut() {
                        if *dst == 0 {
                            *dst = packed_zero;
                        } else {
                            *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
                        }
                    }
                } else {
                    for dst in span.iter_mut() {
                        *dst = blend_premul_u8(*dst, sr8, sg8, sb8, sa8);
                    }
                }
            }
            for px in (x0..flat_x0).chain(flat_x1..x1) {
                let d = sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp);
                let falloff = if d <= 0.0 {
                    0.85
                } else {
                    0.85 * exp_neg_lookup(exp_lut, d * d * inv_two_sigma2)
                };
                if falloff > 0.003 {
                    let sa = (ca * falloff).clamp(0.0, 1.0);
                    let sa8 = (sa * 255.0 + 0.5) as u32;
                    let idx = row_off + px as usize;
                    canvas.pixels[idx] = blend_premul_u8(
                        canvas.pixels[idx],
                        (cr * sa * 255.0 + 0.5) as u32,
                        (cg * sa * 255.0 + 0.5) as u32,
                        (cb * sa * 255.0 + 0.5) as u32,
                        sa8,
                    );
                }
            }
            continue;
        }

        let straight_side = dy.abs() <= flat_half_y;
        let mut px = x0;
        while px < x1 {
            if inside_card_y && px == skip_x0 {
                px = skip_x1;
                continue;
            }
            let d = if straight_side {
                (px as f32 + 0.5 - cx).abs() - hx
            } else {
                sd_rounded_box(px as f32 + 0.5 - cx, dy, hx, hy, rp)
            };
            let falloff = if d <= 0.0 {
                0.85
            } else {
                0.85 * exp_neg_lookup(exp_lut, d * d * inv_two_sigma2)
            };
            if falloff > 0.003 {
                let sa = (ca * falloff).clamp(0.0, 1.0);
                let sa8 = (sa * 255.0 + 0.5) as u32;
                let idx = row_off + px as usize;
                canvas.pixels[idx] = blend_premul_u8(
                    canvas.pixels[idx],
                    (cr * sa * 255.0 + 0.5) as u32,
                    (cg * sa * 255.0 + 0.5) as u32,
                    (cb * sa * 255.0 + 0.5) as u32,
                    sa8,
                );
            }
            px += 1;
        }
    }
}

/// Complete Liquid Glass card specification for [`draw_glass_card`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassCardStyle {
    pub radius: f32,
    pub fill_top: Color,
    pub fill_bottom: Color,
    pub sheen_top: Color,
    pub border_top: Color,
    pub border_bottom: Color,
    pub shadow_color: Color,
    pub shadow_blur: f32,
    pub shadow_offset_y: f32,
    pub ambient_glow: Option<Color>,
}

/// Draws a full Apple-inspired liquid glass card (dual-layer elevation shadow,
/// optional phase aura, frosted body + specular top sheen, 1px luminous rim).
pub fn draw_glass_card(canvas: &mut Canvas, r: RectF, style: &GlassCardStyle) {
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
        (style.shadow_blur * 0.34).max(3.0),
        with_alpha(style.shadow_color, 0.72),
    );
    if let Some(glow) = style.ambient_glow.filter(|g| g.a > 0.002) {
        draw_drop_shadow(canvas, r, style.radius + 2.0, 0.0, 14.0, glow);
    }
    fill_rounded_rect_glass(
        canvas,
        r,
        style.radius,
        style.fill_top,
        style.fill_bottom,
        style.sheen_top,
    );
    stroke_rounded_rect_vgrad(
        canvas,
        r,
        style.radius,
        1.0,
        style.border_top,
        style.border_bottom,
    );
}

/// Fills an anti-aliased circle centered at logical `(cx, cy)` with `radius`.
pub fn fill_circle(canvas: &mut Canvas, cx: f32, cy: f32, radius: f32, color: Color) {
    if radius <= 0.0 || color.a <= 0.0002 {
        return;
    }
    let s = canvas.scale;
    let pcx = cx * s;
    let pcy = cy * s;
    let pr = radius * s;
    let r = RectF {
        x: cx - radius,
        y: cy - radius,
        w: radius * 2.0,
        h: radius * 2.0,
    };
    let (x0, y0, x1, y1) = phys_bounds(canvas, r, 1.5);
    for py in y0..y1 {
        let dy = py as f32 + 0.5 - pcy;
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - pcx;
            let d = (dx * dx + dy * dy).sqrt() - pr;
            let cov = sdf_cov(d);
            if cov > 0.0002 {
                blend_px(canvas, px, py, color, cov);
            }
        }
    }
}

/// Draws a crisp anti-aliased line segment between logical `(ax, ay)` and `(bx, by)`.
pub fn draw_line(
    canvas: &mut Canvas,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    thickness: f32,
    color: Color,
) {
    if thickness <= 0.0 || color.a <= 0.0002 {
        return;
    }
    let s = canvas.scale;
    let pax = ax * s;
    let pay = ay * s;
    let pbx = bx * s;
    let pby = by * s;
    let half_w = (thickness * 0.5 * s).max(0.45);
    let min_x = ax.min(bx);
    let min_y = ay.min(by);
    let box_r = RectF {
        x: min_x,
        y: min_y,
        w: (ax.max(bx) - min_x).max(0.1),
        h: (ay.max(by) - min_y).max(0.1),
    };
    let (x0, y0, x1, y1) = phys_bounds(canvas, box_r, thickness + 1.5);
    let abx = pbx - pax;
    let aby = pby - pay;
    let ab_len2 = (abx * abx + aby * aby).max(1e-6);

    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            let t = (((fx - pax) * abx + (fy - pay) * aby) / ab_len2).clamp(0.0, 1.0);
            let dx = fx - (pax + abx * t);
            let dy = fy - (pay + aby * t);
            let d = (dx * dx + dy * dy).sqrt() - half_w;
            let cov = sdf_cov(d);
            if cov > 0.0002 {
                blend_px(canvas, px, py, color, cov);
            }
        }
    }
}

/// Draws a subtle horizontal separator hairline fading out gently at both ends.
pub fn draw_faded_divider(canvas: &mut Canvas, x: f32, y: f32, width: f32, color: Color) {
    if width <= 2.0 || color.a <= 0.0002 {
        return;
    }
    let s = canvas.scale;
    let py = (y * s).round() as u32;
    if py >= canvas.height {
        return;
    }
    let x0 = (x * s).floor().max(0.0) as u32;
    let x1 = ((x + width) * s).ceil().min(canvas.width as f32) as u32;
    let span = (x1.saturating_sub(x0)).max(1) as f32;
    for px in x0..x1 {
        let u = (px - x0) as f32 / span;
        // Soft edge fade over first & last 12% of width.
        let fade = (u / 0.12).min(1.0).min(((1.0 - u) / 0.12).min(1.0));
        blend_px(canvas, px, py, color, fade);
    }
}

/// Draws a small crisp `<` (`left = true`) or `>` (`left = false`) chevron icon.
pub fn draw_chevron(canvas: &mut Canvas, cx: f32, cy: f32, size: f32, left: bool, color: Color) {
    let h = size * 0.48;
    let w = size * 0.28;
    let dir = if left { -1.0 } else { 1.0 };
    let tip_x = cx + dir * w;
    let back_x = cx - dir * w;
    draw_line(canvas, back_x, cy - h, tip_x, cy, 1.4, color);
    draw_line(canvas, tip_x, cy, back_x, cy + h, 1.4, color);
}
