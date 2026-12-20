//! Liquid Glass design tokens (Dark & Light) and phase-aware Siri palettes.

use crate::color::{lerp_color, rgb8, rgba8, with_alpha, Color};
use crate::sdf::GlassCardStyle;

/// Resolved surface appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

/// Semantic visual phase for voice dictation & OpenCoder full-duplex overlays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SiriPhase {
    #[default]
    Idle,
    VoiceRecording,
    VoicePolish,
    VoiceFinalizing,
    OcListening,
    OcSpeaking,
    OcThinking,
    OcTts,
    OcBargeIn,
    Error,
}

/// Four-lobe luminous spectrum + accent badge colors for one Siri phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SiriPalette {
    pub c0: Color,
    pub c1: Color,
    pub c2: Color,
    pub c3: Color,
    pub ambient_glow: Color,
    pub badge_bg: Color,
    pub badge_border: Color,
    pub badge_fg: Color,
}

/// Complete Liquid Glass palette for Candidate, Voice, and OpenCoder overlays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub dark: bool,
    pub card: GlassCardStyle,
    pub subcard_bg: Color,
    pub subcard_border: Color,
    pub divider: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub preedit_fg: Color,
    pub preedit_accent: Color,
    pub active_pill_tl: Color,
    pub active_pill_br: Color,
    pub active_pill_rim: Color,
    pub active_fg: Color,
    pub active_index_bg: Color,
    pub active_index_fg: Color,
    pub hover_pill_bg: Color,
    pub hover_pill_border: Color,
    pub index_fg: Color,
    pub chip_bg: Color,
    pub chip_border: Color,
    pub chip_fg: Color,
    pub delete_pill_tl: Color,
    pub delete_pill_br: Color,
    pub delete_banner_bg: Color,
    pub delete_fg: Color,
    pub pin_pill_tl: Color,
    pub pin_pill_br: Color,
    pub pin_banner_bg: Color,
    pub pin_fg: Color,
    pub error_fg: Color,
}

/// Builds the full [`ThemePalette`] scaled by `opacity` (`0.5..=1.0`).
pub fn resolve_theme(mode: ThemeMode, opacity: f32) -> ThemePalette {
    let op = opacity.clamp(0.5, 1.0);
    match mode {
        ThemeMode::Dark => dark_palette(op),
        ThemeMode::Light => light_palette(op),
    }
}

fn dark_palette(op: f32) -> ThemePalette {
    ThemePalette {
        dark: true,
        card: GlassCardStyle {
            radius: 17.0,
            fill_top: with_alpha(rgb8(26, 31, 50), 0.93 * op),
            fill_bottom: with_alpha(rgb8(11, 14, 24), 0.96 * op),
            sheen_top: rgba8(255, 255, 255, 34),
            border_top: rgba8(255, 255, 255, 88),
            border_bottom: rgba8(148, 163, 184, 34),
            shadow_color: rgba8(0, 0, 0, 155),
            shadow_blur: 19.0,
            shadow_offset_y: 8.5,
            ambient_glow: None,
        },
        subcard_bg: rgba8(255, 255, 255, 16),
        subcard_border: rgba8(255, 255, 255, 30),
        divider: rgba8(255, 255, 255, 34),
        text_primary: rgb8(246, 249, 255),
        text_secondary: rgba8(206, 217, 232, 236),
        text_muted: rgba8(148, 163, 184, 215),
        preedit_fg: rgb8(250, 252, 255),
        preedit_accent: rgb8(96, 165, 250),
        active_pill_tl: rgba8(56, 139, 253, 250),
        active_pill_br: rgba8(139, 92, 246, 250),
        active_pill_rim: rgba8(255, 255, 255, 118),
        active_fg: rgb8(255, 255, 255),
        active_index_bg: rgba8(255, 255, 255, 56),
        active_index_fg: rgb8(255, 255, 255),
        hover_pill_bg: rgba8(255, 255, 255, 24),
        hover_pill_border: rgba8(255, 255, 255, 54),
        index_fg: rgba8(158, 174, 198, 222),
        chip_bg: rgba8(255, 255, 255, 19),
        chip_border: rgba8(255, 255, 255, 42),
        chip_fg: rgba8(216, 226, 240, 235),
        delete_pill_tl: rgba8(239, 68, 68, 242),
        delete_pill_br: rgba8(190, 18, 60, 245),
        delete_banner_bg: rgba8(239, 68, 68, 36),
        delete_fg: rgb8(252, 165, 165),
        pin_pill_tl: rgba8(20, 184, 166, 242),
        pin_pill_br: rgba8(14, 116, 144, 245),
        pin_banner_bg: rgba8(20, 184, 166, 36),
        pin_fg: rgb8(153, 246, 228),
        error_fg: rgb8(253, 164, 175),
    }
}

fn light_palette(op: f32) -> ThemePalette {
    ThemePalette {
        dark: false,
        card: GlassCardStyle {
            radius: 17.0,
            fill_top: with_alpha(rgb8(255, 255, 255), 0.96 * op),
            fill_bottom: with_alpha(rgb8(239, 244, 253), 0.97 * op),
            sheen_top: rgba8(255, 255, 255, 148),
            border_top: rgba8(255, 255, 255, 248),
            border_bottom: rgba8(148, 163, 184, 112),
            shadow_color: rgba8(15, 23, 42, 64),
            shadow_blur: 17.0,
            shadow_offset_y: 7.5,
            ambient_glow: None,
        },
        subcard_bg: rgba8(15, 23, 42, 12),
        subcard_border: rgba8(15, 23, 42, 26),
        divider: rgba8(15, 23, 42, 26),
        text_primary: rgb8(15, 23, 42),
        text_secondary: rgba8(51, 65, 85, 238),
        text_muted: rgba8(100, 116, 139, 225),
        preedit_fg: rgb8(15, 23, 42),
        preedit_accent: rgb8(37, 99, 235),
        active_pill_tl: rgba8(37, 99, 235, 250),
        active_pill_br: rgba8(109, 40, 217, 246),
        active_pill_rim: rgba8(255, 255, 255, 145),
        active_fg: rgb8(255, 255, 255),
        active_index_bg: rgba8(255, 255, 255, 64),
        active_index_fg: rgb8(255, 255, 255),
        hover_pill_bg: rgba8(37, 99, 235, 22),
        hover_pill_border: rgba8(37, 99, 235, 64),
        index_fg: rgba8(100, 116, 139, 230),
        chip_bg: rgba8(15, 23, 42, 15),
        chip_border: rgba8(15, 23, 42, 32),
        chip_fg: rgba8(51, 65, 85, 235),
        delete_pill_tl: rgba8(225, 29, 72, 242),
        delete_pill_br: rgba8(185, 28, 28, 245),
        delete_banner_bg: rgba8(225, 29, 72, 24),
        delete_fg: rgb8(185, 28, 28),
        pin_pill_tl: rgba8(13, 148, 136, 242),
        pin_pill_br: rgba8(2, 132, 199, 245),
        pin_banner_bg: rgba8(13, 148, 136, 24),
        pin_fg: rgb8(15, 118, 110),
        error_fg: rgb8(190, 18, 60),
    }
}

/// Curated Apple-Siri-inspired iridescent color palette per voice/OpenCoder phase.
pub fn siri_palette_for(phase: SiriPhase, dark: bool) -> SiriPalette {
    let badge_alpha = if dark { 42 } else { 30 };
    let border_alpha = if dark { 95 } else { 78 };
    let glow_alpha = if dark { 52 } else { 34 };
    let make = |c0, c1, c2, c3, accent: Color, fg_dark: Color, fg_light: Color| SiriPalette {
        c0,
        c1,
        c2,
        c3,
        ambient_glow: with_alpha(accent, glow_alpha as f32 / 255.0),
        badge_bg: with_alpha(accent, badge_alpha as f32 / 255.0),
        badge_border: with_alpha(accent, border_alpha as f32 / 255.0),
        badge_fg: if dark { fg_dark } else { fg_light },
    };

    match phase {
        SiriPhase::VoiceRecording | SiriPhase::OcSpeaking => make(
            rgb8(56, 189, 248), // Electric Cyan
            rgb8(168, 85, 247), // Siri Violet
            rgb8(244, 63, 94),  // Luminous Rose-Magenta
            rgb8(45, 212, 191), // Mint Aqua
            rgb8(139, 92, 246),
            rgb8(233, 213, 255),
            rgb8(91, 33, 182),
        ),
        SiriPhase::VoicePolish => make(
            rgb8(168, 85, 247), // Iridescent Violet
            rgb8(245, 158, 11), // Warm Amber Gold
            rgb8(56, 189, 248), // Sky Cyan
            rgb8(236, 72, 153), // Fuchsia Spark
            rgb8(217, 70, 239),
            rgb8(253, 230, 138),
            rgb8(146, 64, 14),
        ),
        SiriPhase::VoiceFinalizing | SiriPhase::OcThinking => make(
            rgb8(99, 102, 241),  // Orbital Indigo
            rgb8(56, 189, 248),  // Azure Stream
            rgb8(192, 132, 252), // Lavender Plasma
            rgb8(129, 140, 248), // Soft Periwinkle
            rgb8(99, 102, 241),
            rgb8(199, 210, 254),
            rgb8(55, 48, 163),
        ),
        SiriPhase::OcListening | SiriPhase::Idle => make(
            rgb8(56, 189, 248),  // Calm Sapphire Cyan
            rgb8(59, 130, 246),  // Deep Sky Blue
            rgb8(45, 212, 191),  // Soft Teal
            rgb8(129, 140, 248), // Cool Indigo
            rgb8(56, 189, 248),
            rgb8(186, 230, 253),
            rgb8(3, 105, 161),
        ),
        SiriPhase::OcTts => make(
            rgb8(16, 185, 129),  // Emerald Wave
            rgb8(6, 182, 212),   // Cyan Lagoon
            rgb8(56, 189, 248),  // Sky Mist
            rgb8(110, 231, 183), // Mint Glow
            rgb8(16, 185, 129),
            rgb8(167, 243, 208),
            rgb8(6, 95, 70),
        ),
        SiriPhase::OcBargeIn => make(
            rgb8(244, 63, 94),  // Urgent Coral Magenta
            rgb8(251, 146, 60), // Solar Orange
            rgb8(168, 85, 247), // Violet Flare
            rgb8(56, 189, 248), // Crisp Cyan
            rgb8(244, 63, 94),
            rgb8(254, 205, 211),
            rgb8(159, 18, 57),
        ),
        SiriPhase::Error => make(
            rgb8(239, 68, 68),
            rgb8(244, 63, 94),
            rgb8(251, 113, 133),
            rgb8(185, 28, 28),
            rgb8(239, 68, 68),
            rgb8(254, 202, 202),
            rgb8(153, 27, 27),
        ),
    }
}

/// Smoothly blends two [`SiriPalette`] values (`t` in `0.0..=1.0`) for fluid
/// cross-fades across listening/speaking/thinking/TTS state transitions.
pub fn lerp_siri_palette(a: SiriPalette, b: SiriPalette, t: f32) -> SiriPalette {
    SiriPalette {
        c0: lerp_color(a.c0, b.c0, t),
        c1: lerp_color(a.c1, b.c1, t),
        c2: lerp_color(a.c2, b.c2, t),
        c3: lerp_color(a.c3, b.c3, t),
        ambient_glow: lerp_color(a.ambient_glow, b.ambient_glow, t),
        badge_bg: lerp_color(a.badge_bg, b.badge_bg, t),
        badge_border: lerp_color(a.badge_border, b.badge_border, t),
        badge_fg: lerp_color(a.badge_fg, b.badge_fg, t),
    }
}
