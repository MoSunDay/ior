//! Pure-Rust Siri-inspired 4-layer holographic silk audio wave renderer.
//!
//! Draws 4 overlapping phase-shifted iridescent silk ribbons (3 lush chromatic
//! harmonic layers + 1 razor-fine diamond brilliance filament) tapered cleanly
//! with a raised-cosine bell window at both horizontal ends, plus a central
//! vocal bloom core and gliding crest highlight (Dark & Light dual-mode tuned).

use crate::canvas::{Canvas, RectF};
use crate::color::{
    blend_luminous_fast, blend_premul_u8, exp_neg_lookup, exp_neg_lut, lerp_color, rgba_f,
};
use crate::model::AudioEnergy;
use crate::theme::{SiriPalette, SiriPhase};

const WAVE_STACK_COLS: usize = 1024;

#[derive(Clone, Copy, Default)]
struct WaveCol {
    env: f32,
    edge_fade: f32,
    center_bloom_x: f32,
    max_abs_dy: f32,
    wave_y: [f32; 4],
    wave_env_lim: [f32; 4],
    wave_inv_env: [f32; 4],
    wave_ridge_gain: [f32; 4],
}

/// Draws the animated 4-layer Siri holographic silk wave strip inside `bounds`.
pub fn draw_siri_wave(
    canvas: &mut Canvas,
    bounds: RectF,
    phase: SiriPhase,
    time_sec: f32,
    energy: AudioEnergy,
    palette: &SiriPalette,
    dark_surface: bool,
) {
    if bounds.w <= 8.0 || bounds.h <= 4.0 {
        return;
    }
    let s = canvas.scale;
    let x0 = (bounds.x * s).floor().max(0.0) as u32;
    let y0 = (bounds.y * s).floor().max(0.0) as u32;
    let x1 = ((bounds.x + bounds.w) * s).ceil().min(canvas.width as f32) as u32;
    let y1 = ((bounds.y + bounds.h) * s).ceil().min(canvas.height as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let col_count = (x1 - x0) as usize;
    let mid_y = (bounds.y + bounds.h * 0.5) * s;
    let max_amp = (bounds.h * 0.45) * s;
    let inv_half_w = 2.0 / (col_count as f32).max(1.0);

    let (base_amp, speed_mul, shimmer_mode) = match phase {
        SiriPhase::VoiceFinalizing | SiriPhase::OcThinking => (0.30, 1.90, true),
        SiriPhase::OcBargeIn => (0.48, 2.25, false),
        SiriPhase::OcTts => (0.26, 1.18, false),
        SiriPhase::VoiceRecording | SiriPhase::OcSpeaking | SiriPhase::VoicePolish => {
            (0.18, 1.38, false)
        }
        SiriPhase::OcListening | SiriPhase::Idle => (0.14, 0.80, false),
        SiriPhase::Error => (0.08, 0.45, false),
    };

    let drive = energy.rms.clamp(0.0, 1.0);
    let filament_col = lerp_color(
        palette.c3,
        rgba_f(1.0, 1.0, 1.0, 1.0),
        if dark_surface { 0.35 } else { 0.08 },
    );
    let colors = [palette.c0, palette.c1, palette.c2, filament_col];
    let freqs = [2.05_f32, 2.95, 3.95, 5.10];
    let speeds = [3.05_f32, -2.50, 3.95, -4.65];
    let phases = [0.0_f32, 1.75, 3.55, 5.10];
    let band_drives = [
        (base_amp + 0.78 * (0.45 * drive + 0.55 * energy.bands[0])).clamp(0.09, 1.0),
        (base_amp + 0.84 * (0.40 * drive + 0.60 * energy.bands[1])).clamp(0.09, 1.0),
        (base_amp + 0.82 * (0.35 * drive + 0.65 * energy.bands[2])).clamp(0.09, 1.0),
        (base_amp * 0.85 + 0.80 * (0.30 * drive + 0.70 * energy.bands[3])).clamp(0.08, 1.0),
    ];

    // Precompute per-column wave tables in O(W) on stack (zero heap allocs for <= 1024px).
    let mut stack_cols = [WaveCol::default(); WAVE_STACK_COLS];
    let mut heap_cols: Vec<WaveCol> = Vec::new();
    let cols: &mut [WaveCol] = if col_count <= WAVE_STACK_COLS {
        &mut stack_cols[..col_count]
    } else {
        heap_cols.resize(col_count, WaveCol::default());
        &mut heap_cols
    };
    let exp_lut = exp_neg_lut();
    let spark_pos = (time_sec * 0.72).sin() * 0.62;
    let ph_arr = [
        time_sec * speeds[0] * speed_mul + phases[0],
        time_sec * speeds[1] * speed_mul + phases[1],
        time_sec * speeds[2] * speed_mul + phases[2],
        time_sec * speeds[3] * speed_mul + phases[3],
    ];
    let ridge_sigma = (1.10 * s).max(0.92);
    let inv_ridge2 = 1.0 / (2.0 * ridge_sigma * ridge_sigma);
    let fine_sigma = (0.72 * s).max(0.65);
    let inv_fine2 = 1.0 / (2.0 * fine_sigma * fine_sigma);
    let ridge_cutoff = 4.0 * ridge_sigma;
    let fine_cutoff = 4.0 * fine_sigma;
    let mut global_max_wave_dy = 0.0_f32;

    for (c, col) in cols.iter_mut().enumerate() {
        let u = (c as f32 + 0.5) * inv_half_w - 1.0; // -1..+1
        let one_minus = (1.0 - u * u).max(0.0);
        let win = one_minus * one_minus;
        col.env = win;
        col.edge_fade = if win > 0.002 { win.powf(0.85) } else { 0.0 };
        col.center_bloom_x = exp_neg_lookup(exp_lut, u * u * 3.6) * win;
        let sd = (u - spark_pos) * 3.4;
        let sparkle_x = 1.0 + 0.32 * exp_neg_lookup(exp_lut, sd * sd);
        let mut col_max_dy = 0.0_f32;

        for k in 0..4 {
            let ph = ph_arr[k];
            let primary = (u * freqs[k] * std::f32::consts::PI + ph).sin();
            let harmonic = 0.34 * (u * freqs[k] * 1.85 * std::f32::consts::PI - ph * 1.24).cos();
            let shimmer = if shimmer_mode {
                let travel =
                    ((u - ((time_sec * 0.95 + k as f32 * 0.25).fract() * 2.4 - 1.2)) * 3.2).powi(2);
                0.35 + 0.65 * exp_neg_lookup(exp_lut, travel)
            } else {
                1.0
            };
            let amp_mul = if k == 3 { 0.62 } else { 0.76 };
            let amp_px = max_amp * band_drives[k] * win * shimmer;
            col.wave_y[k] = (primary + harmonic) * amp_mul * amp_px;
            let env_h = (amp_px.abs() * if k == 3 { 0.42 } else { 0.85 }).max(1.10 * s * win);
            col.wave_env_lim[k] = env_h + 2.0 * s;
            col.wave_inv_env[k] = 1.0 / (env_h.max(1.0) * 1.12);
            col.wave_ridge_gain[k] = (0.52 + 0.48 * band_drives[k]) * sparkle_x * col.edge_fade;
            let r_lim = col.wave_y[k].abs() + if k == 3 { fine_cutoff } else { ridge_cutoff };
            let k_lim = if k == 3 {
                r_lim
            } else {
                r_lim.max(col.wave_env_lim[k])
            };
            if k_lim > col_max_dy {
                col_max_dy = k_lim;
            }
        }
        col.max_abs_dy = col_max_dy;
        if win > 0.002 && col_max_dy > global_max_wave_dy {
            global_max_wave_dy = col_max_dy;
        }
    }

    let intensity_scale = if dark_surface { 0.84 } else { 0.82 };
    let baseline_col = lerp_color(palette.c0, palette.c1, 0.5);
    let bloom_col = lerp_color(palette.c1, palette.c2, 0.45);
    let bloom_strength = (0.14 + 0.26 * drive) * if dark_surface { 1.0 } else { 0.55 };

    let cw = canvas.width as usize;
    for py in y0..y1 {
        let dy = py as f32 + 0.5 - mid_y;
        let abs_dy = dy.abs();
        let center_line = exp_neg_lookup(exp_lut, abs_dy * abs_dy / (1.25 * s * s)) * 0.26;
        let bloom_y = exp_neg_lookup(exp_lut, abs_dy * abs_dy / (28.0 * s * s)) * bloom_strength;
        let row_has_base = center_line > 0.001 || bloom_y > 0.001;
        if !row_has_base && abs_dy > global_max_wave_dy {
            continue;
        }
        let row_off = (py as usize) * cw + x0 as usize;
        let row_slice = &mut canvas.pixels[row_off..row_off + col_count];
        for (c, col) in cols.iter().enumerate() {
            let w = col.env;
            if w <= 0.002 || (!row_has_base && abs_dy > col.max_abs_dy) {
                continue;
            }
            let edge_fade = col.edge_fade;
            let cb = bloom_y * col.center_bloom_x;
            let mut r_sum = baseline_col.r * center_line * edge_fade + bloom_col.r * cb;
            let mut g_sum = baseline_col.g * center_line * edge_fade + bloom_col.g * cb;
            let mut b_sum = baseline_col.b * center_line * edge_fade + bloom_col.b * cb;
            let mut w_sum = center_line * edge_fade + cb * 0.75;
            let mut a_sum = center_line * edge_fade * 0.45 + cb * 0.35;
            let mut peak_ridge = 0.0_f32;

            if abs_dy <= col.max_abs_dy {
                for k in 0..4 {
                    let wy = col.wave_y[k];
                    let is_fine = k == 3;
                    let body = if !is_fine && abs_dy <= col.wave_env_lim[k] {
                        let t = (abs_dy * col.wave_inv_env[k]).min(1.0);
                        (1.0 - t * t) * 0.24 * w
                    } else {
                        0.0
                    };
                    let d1 = dy - wy;
                    let inv_r = if is_fine { inv_fine2 } else { inv_ridge2 };
                    let x1 = d1 * d1 * inv_r;
                    let ridge1 = if x1 < 8.0 {
                        exp_neg_lookup(exp_lut, x1)
                    } else {
                        0.0
                    };
                    let ridge2 = if is_fine {
                        0.0
                    } else {
                        let d2 = dy + wy * 0.74;
                        let x2 = d2 * d2 * inv_r;
                        if x2 < 8.0 {
                            exp_neg_lookup(exp_lut, x2) * 0.44
                        } else {
                            0.0
                        }
                    };
                    let gain = col.wave_ridge_gain[k];
                    let ridge_w = if is_fine { 0.46 } else { 0.52 };
                    let ridge_val = (ridge1 + ridge2) * ridge_w * gain;
                    let r1_peak = ridge1 * gain;
                    if r1_peak > peak_ridge {
                        peak_ridge = r1_peak;
                    }
                    let contrib = (body + ridge_val) * intensity_scale;

                    if contrib > 0.002 {
                        let color = colors[k];
                        r_sum += color.r * contrib;
                        g_sum += color.g * contrib;
                        b_sum += color.b * contrib;
                        w_sum += contrib;
                        a_sum += contrib * 0.36;
                    }
                }
            }

            if dark_surface {
                if r_sum > 0.003 || g_sum > 0.003 || b_sum > 0.003 {
                    row_slice[c] =
                        blend_luminous_fast(row_slice[c], r_sum, g_sum, b_sum, a_sum.min(0.62));
                }
            } else if w_sum > 0.004 {
                let inv_w = 1.0 / w_sum;
                let sheen = (peak_ridge * 0.24).clamp(0.0, 0.28);
                let a = (w_sum * 0.90).clamp(0.0, 0.94);
                let sa_scale = a * 255.0;
                let sa8 = (sa_scale + 0.5) as u32;
                let sr8 =
                    (((r_sum * inv_w) * 0.74 + sheen).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                let sg8 =
                    (((g_sum * inv_w) * 0.72 + sheen).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                let sb8 =
                    (((b_sum * inv_w) * 0.84 + sheen).clamp(0.0, 1.0) * sa_scale + 0.5) as u32;
                row_slice[c] = blend_premul_u8(row_slice[c], sr8, sg8, sb8, sa8);
            }
        }
    }
}
