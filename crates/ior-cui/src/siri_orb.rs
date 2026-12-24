//! Pure-Rust analytical pixel shader for the flagship Apple-Siri-inspired
//! 3D fluid glass orb (zero external crates, zero `unsafe`, 60fps CPU-friendly).
//!
//! Renders a thick translucent crystal sphere housing 5 interwoven 3D-swirled
//! plasma silk ribbons driven by 4-band microphone/TTS telemetry, internal
//! caustic refraction, iridescent Fresnel rim, dual crystal specular reflections,
//! bottom bounce arc, and voice-triggered chromatic ripple rings (Dark & Light).

use crate::canvas::Canvas;
use crate::color::{
    blend_luminous_fast, blend_premul_u8, exp_neg_lookup, exp_neg_lut, fast_sin, lerp_color, rgba8,
    rgba_f,
};
use crate::model::AudioEnergy;
use crate::theme::{SiriPalette, SiriPhase};

/// Draws the animated 3D Siri fluid orb centered at logical `(cx, cy)` with `radius`.
#[allow(clippy::too_many_arguments)]
pub fn draw_siri_orb(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    phase: SiriPhase,
    time_sec: f32,
    energy: AudioEnergy,
    palette: &SiriPalette,
    dark_surface: bool,
) {
    if radius <= 2.0 {
        return;
    }
    let s = canvas.scale;
    let pcx = cx * s;
    let pcy = cy * s;
    let pr = radius * s;
    let inv_pr = 1.0 / pr;

    // Bounding region includes outer chromatic bloom and expanding voice ripple.
    let halo_r = pr * 1.56;
    let x0 = (pcx - halo_r).floor().max(0.0) as u32;
    let y0 = (pcy - halo_r).floor().max(0.0) as u32;
    let x1 = (pcx + halo_r).ceil().min(canvas.width as f32) as u32;
    let y1 = (pcy + halo_r).ceil().min(canvas.height as f32) as u32;

    let speed = match phase {
        SiriPhase::VoiceFinalizing | SiriPhase::OcThinking => 2.20,
        SiriPhase::OcBargeIn => 2.55,
        SiriPhase::VoiceRecording | SiriPhase::OcSpeaking | SiriPhase::VoicePolish => 1.40,
        SiriPhase::OcTts => 1.20,
        SiriPhase::OcListening | SiriPhase::Idle => 0.78,
        SiriPhase::Error => 0.55,
    };
    let t = time_sec * speed;

    let breath = 0.5 + 0.5 * (time_sec * 2.15).sin();
    let voice_drive = (energy.rms * 1.18).clamp(0.0, 1.0);
    let activity = match phase {
        SiriPhase::VoiceFinalizing | SiriPhase::OcThinking => 0.62 + 0.16 * breath,
        SiriPhase::OcBargeIn => 0.96,
        SiriPhase::Error => 0.30 + 0.20 * breath,
        _ => (0.26 + 0.10 * breath + 0.74 * voice_drive).clamp(0.20, 1.0),
    };

    // 5 interwoven silk plasma lobes: 4 frequency-band ribbons + 1 luminous diamond thread.
    let star_tint = lerp_color(
        lerp_color(palette.c0, palette.c2, 0.5),
        rgba_f(1.0, 1.0, 1.0, 1.0),
        0.32,
    );
    let lobe_colors = [palette.c0, palette.c1, palette.c2, palette.c3, star_tint];
    let lobe_angles = [
        t * 1.06 + 0.22,
        -t * 0.88 + 1.75,
        t * 1.44 + 3.30,
        -t * 1.22 + 4.80,
        t * 1.75 + 2.45,
    ];
    let lobe_bands = [
        (0.24 + energy.bands[0] * 0.96).clamp(0.20, 1.18),
        (0.24 + energy.bands[1] * 0.96).clamp(0.20, 1.18),
        (0.24 + energy.bands[2] * 0.96).clamp(0.20, 1.18),
        (0.24 + energy.bands[3] * 0.96).clamp(0.20, 1.18),
        (0.22 + 0.55 * energy.bands[2] + 0.55 * energy.bands[3]).clamp(0.18, 1.15),
    ];

    let mut cos_a = [0.0_f32; 5];
    let mut sin_a = [0.0_f32; 5];
    let mut off_x = [0.0_f32; 5];
    let mut off_y = [0.0_f32; 5];
    let mut inv_sx2 = [0.0_f32; 5];
    let mut inv_sy2 = [0.0_f32; 5];
    let mut gain = [0.0_f32; 5];

    for k in 0..5 {
        let a = lobe_angles[k];
        cos_a[k] = a.cos();
        sin_a[k] = a.sin();
        let orbit = if k == 4 {
            0.14 + 0.12 * lobe_bands[k]
        } else {
            0.22 + 0.14 * lobe_bands[k] + 0.06 * (t * (0.92 + k as f32 * 0.33)).sin()
        };
        let orbit_a = a * 0.74 + (k as f32) * 1.32;
        off_x[k] = orbit * orbit_a.cos();
        off_y[k] = orbit * orbit_a.sin();
        let (sx, sy) = if k == 4 {
            (0.62 + 0.12 * lobe_bands[k], 0.13 + 0.05 * lobe_bands[k])
        } else {
            (0.55 + 0.16 * lobe_bands[k], 0.22 + 0.10 * lobe_bands[k])
        };
        inv_sx2[k] = 1.0 / (sx * sx);
        inv_sy2[k] = 1.0 / (sy * sy);
        let base_g = if k == 4 { 0.28 } else { 0.32 };
        gain[k] = (base_g + 0.32 * lobe_bands[k]) * (0.76 + 0.28 * activity);
    }

    // Deep crystal cavity so internal iridescent silk gleams on both dark and light glass.
    let core_dark = if dark_surface {
        rgba8(7, 10, 24, 238)
    } else {
        rgba8(14, 18, 40, 232)
    };
    let core_edge = lerp_color(core_dark, palette.c1, 0.26);

    // Subtle vocal pulse & expanding voice ripple ring parameters.
    let pulse_scale = 1.0 + 0.048 * voice_drive + 0.015 * breath;
    let inv_pulse = 1.0 / pulse_scale;
    let swirl_strength = 0.34 * (0.60 + 0.55 * voice_drive);
    let ripple_t = (time_sec * 1.10).fract();
    let ripple_r = 1.02 + ripple_t * 0.42;
    let ripple_amp = if phase == SiriPhase::Error {
        0.0
    } else {
        let drive = (voice_drive - 0.14).max(0.0) * 1.15
            + if matches!(
                phase,
                SiriPhase::OcBargeIn | SiriPhase::OcThinking | SiriPhase::VoiceFinalizing
            ) {
                0.28
            } else {
                0.0
            };
        drive.clamp(0.0, 1.0) * (1.0 - ripple_t).powi(2) * 0.48
    };

    let heart_base = lerp_color(palette.c0, palette.c2, 0.48);
    let bounce_col = lerp_color(palette.c1, palette.c3, 0.5);
    let exp_lut = exp_neg_lut();
    // Precompute angle-addition trig terms once per frame (replaces ~20k `atan2`/`cos`/`sin`).
    let (halo_cos_t, halo_sin_t) = ((t * 0.68).cos(), (t * 0.68).sin());
    let (halo2_cos_t, halo2_sin_t) = ((t * 0.68 + 2.1).cos(), (t * 0.68 + 2.1).sin());
    let (rim_cos_t, rim_sin_t) = ((-t * 0.85).cos(), (-t * 0.85).sin());
    let cw = canvas.width as usize;
    let pr_pulse = pr * pulse_scale;

    for py in y0..y1 {
        let ny = ((py as f32 + 0.5 - pcy) * inv_pr) * inv_pulse;
        let ny2 = ny * ny;
        if ny2 > 2.44 {
            continue;
        }
        let max_dx = (2.44 - ny2).sqrt() * pr_pulse + 1.0;
        let rx0 = (pcx - max_dx).floor().max(x0 as f32) as u32;
        let rx1 = (pcx + max_dx).ceil().min(x1 as f32) as u32;
        if rx1 <= rx0 {
            continue;
        }
        let row_off = (py as usize) * cw;
        let row = &mut canvas.pixels[row_off..row_off + cw];
        for px in rx0..rx1 {
            let nx = ((px as f32 + 0.5 - pcx) * inv_pr) * inv_pulse;
            let r2 = nx * nx + ny2;
            if r2 > 2.44 {
                continue;
            }
            let r = r2.sqrt();
            let inv_r = if r > 1e-5 { 1.0 / r } else { 0.0 };
            let ux = nx * inv_r; // cos(atan2(ny, nx))
            let uy = ny * inv_r; // sin(atan2(ny, nx))
            let p_ref = &mut row[px as usize];

            // 1. Chromatic outer bloom halo + expanding vocal ripple ring.
            if r > 0.88 {
                let d_out = (r - 0.96).max(0.0);
                let halo = exp_neg_lookup(exp_lut, d_out * d_out * 11.2) * (0.25 + 0.30 * activity);
                let rip = if ripple_amp > 0.005 {
                    let dr = r - ripple_r;
                    exp_neg_lookup(exp_lut, dr * dr * 320.0) * ripple_amp
                } else {
                    0.0
                };
                let glow = halo + rip;
                if glow > 0.004 {
                    let w0 = 0.5 + 0.5 * (ux * halo_cos_t - uy * halo_sin_t);
                    let w1 = 0.5 + 0.5 * (ux * halo2_cos_t - uy * halo2_sin_t);
                    let hc = lerp_color(
                        lerp_color(palette.c0, palette.c1, w0),
                        palette.c2,
                        w1 * 0.55,
                    );
                    if dark_surface {
                        *p_ref = blend_luminous_fast(
                            *p_ref,
                            hc.r * glow * 0.90,
                            hc.g * glow * 0.90,
                            hc.b * glow * 0.90,
                            (glow * 0.56).min(0.65),
                        );
                    } else {
                        let sa = (glow * 0.65).clamp(0.0, 0.58);
                        let s255 = sa * 255.0;
                        let sa8 = (s255 + 0.5) as u32;
                        *p_ref = blend_premul_u8(
                            *p_ref,
                            ((hc.r * 0.80).clamp(0.0, 1.0) * s255 + 0.5) as u32,
                            ((hc.g * 0.78).clamp(0.0, 1.0) * s255 + 0.5) as u32,
                            ((hc.b * 0.88).clamp(0.0, 1.0) * s255 + 0.5) as u32,
                            sa8,
                        );
                    }
                }
            }

            // Analytical AA sphere mask at `r == 1.0`.
            let edge_px = (r - 1.0) * pr_pulse;
            let sphere_cov = (0.5 - edge_px).clamp(0.0, 1.0);
            if sphere_cov <= 0.001 {
                continue;
            }

            // 2. Deep crystal cavity background.
            let radial_t = r.min(1.0);
            let cavity = lerp_color(core_dark, core_edge, radial_t * radial_t * 0.78);
            let cav_s255 = cavity.a.clamp(0.0, 1.0) * sphere_cov * 255.0;
            let cav_a8 = (cav_s255 + 0.5) as u32;
            *p_ref = blend_premul_u8(
                *p_ref,
                (cavity.r.clamp(0.0, 1.0) * cav_s255 + 0.5) as u32,
                (cavity.g.clamp(0.0, 1.0) * cav_s255 + 0.5) as u32,
                (cavity.b.clamp(0.0, 1.0) * cav_s255 + 0.5) as u32,
                cav_a8,
            );

            // 3. Spherical lens refraction + depth swirl (|swirl| <= 0.39 -> exact 2-term Taylor).
            let z = (1.0 - r2.min(0.999)).sqrt();
            let lens = 0.74 + 0.30 * z;
            let swirl = swirl_strength * (1.0 - z);
            let sw2 = swirl * swirl;
            let sw_c = 1.0 - 0.5 * sw2;
            let sw_s = swirl * (1.0 - sw2 * (1.0 / 6.0));
            let sx = (nx * sw_c - ny * sw_s) * lens;
            let sy = (nx * sw_s + ny * sw_c) * lens;

            // 4. Accumulate 5 interwoven luminous silk plasma lobes.
            let mut lr = 0.0_f32;
            let mut lg = 0.0_f32;
            let mut lb = 0.0_f32;

            for k in 0..5 {
                let dx = sx - off_x[k];
                let dy = sy - off_y[k];
                let u = dx * cos_a[k] + dy * sin_a[k];
                let v_base = -dx * sin_a[k] + dy * cos_a[k];
                let curl = 0.20 * fast_sin(u * 3.2 + t * 1.45 + k as f32 * 1.25);
                let v = v_base + curl;
                let v2 = v * v * inv_sy2[k];
                let u2 = u * u * inv_sx2[k];
                let e = exp_neg_lookup(exp_lut, u2 + v2);
                let filament = exp_neg_lookup(exp_lut, v2 * 4.8 + u2 * 1.12);
                let intensity = (e * 0.54 + filament * 0.56) * gain[k];
                let col = lobe_colors[k];
                lr += col.r * intensity;
                lg += col.g * intensity;
                lb += col.b * intensity;
            }

            // Chromatic-preserving highlight knee keeps jewel hues saturated at peak volume.
            let max_c = lr.max(lg).max(lb);
            if max_c > 0.66 {
                let scale_c =
                    (0.66 + 0.44 * (1.0 - exp_neg_lookup(exp_lut, 1.45 * (max_c - 0.66)))) / max_c;
                lr *= scale_c;
                lg *= scale_c;
                lb *= scale_c;
            }

            // Central caustic heart glow.
            let core_glow = exp_neg_lookup(exp_lut, r2 * 5.2) * (0.14 + 0.24 * voice_drive);
            lr += (heart_base.r * 0.70 + 0.30) * core_glow;
            lg += (heart_base.g * 0.70 + 0.30) * core_glow;
            lb += (heart_base.b * 0.70 + 0.30) * core_glow;

            // 5. Internal refractive caustic ring (`r ≈ 0.84`) + iridescent Fresnel rim.
            let caustic_d = (radial_t - 0.84) * 7.5;
            let caustic_ring =
                exp_neg_lookup(exp_lut, caustic_d * caustic_d) * (0.16 + 0.14 * activity);
            let fresnel = radial_t.powi(3) * (0.38 + 0.24 * activity) + caustic_ring;
            let rim_cos = ux * rim_cos_t - uy * rim_sin_t;
            let rim_sin = uy * rim_cos_t + ux * rim_sin_t;
            let rim_c = lerp_color(
                palette.c0,
                lerp_color(palette.c1, palette.c2, 0.5 + 0.5 * rim_sin),
                0.5 + 0.5 * rim_cos,
            );
            lr += (rim_c.r * 0.74 + 0.26) * fresnel;
            lg += (rim_c.g * 0.74 + 0.26) * fresnel;
            lb += (rim_c.b * 0.74 + 0.26) * fresnel;

            // 6. Dual 3D crystal top-left specular crescent + crisp pinpoint sparkle + bottom bounce.
            let hx = nx + 0.28;
            let hy = ny + 0.38;
            let spec_crescent = exp_neg_lookup(exp_lut, (hx * hx * 3.6 + hy * hy * 7.4) * 2.5)
                * 0.48
                * (1.0 - radial_t * 0.32);
            let px2 = nx + 0.44;
            let py2 = ny + 0.46;
            let spec_spark = exp_neg_lookup(exp_lut, (px2 * px2 + py2 * py2) * 34.0) * 0.52;
            let spec = spec_crescent + spec_spark;
            lr += spec;
            lg += spec;
            lb += spec * 1.05;

            if ny > 0.22 {
                let bx = nx - 0.20;
                let by = ny - 0.62;
                let bounce = exp_neg_lookup(exp_lut, (bx * bx * 3.0 + by * by * 9.5) * 2.2) * 0.22;
                lr += bounce_col.r * bounce;
                lg += bounce_col.g * bounce;
                lb += bounce_col.b * bounce;
            }

            *p_ref = blend_luminous_fast(
                *p_ref,
                lr * sphere_cov,
                lg * sphere_cov,
                lb * sphere_cov,
                0.0,
            );

            // Crisp 1px refractive outer glass rim ring.
            let rim_ring = (0.5 - (edge_px + 0.5).abs()).clamp(0.0, 1.0);
            if rim_ring > 0.01 {
                let ring_a = if dark_surface { 0.40 } else { 0.50 };
                let a8 = (ring_a * rim_ring * 255.0 + 0.5) as u32;
                *p_ref = blend_premul_u8(*p_ref, a8, a8, a8, a8);
            }
        }
    }
}
