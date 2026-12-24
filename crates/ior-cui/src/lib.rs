//! `ior-cui`: zero-dependency pure-Rust Canvas/Custom UI rendering engine for
//! `ior` (shared across Linux Wayland/X11 and macOS transparent surfaces).
//!
//! Architecture:
//! - `color`: premultiplied BGRA8888/ARGB8888 blending & Bayer dithering
//! - `canvas`: HiDPI software framebuffer + zero-dep PNG encoder
//! - `sdf`: analytical anti-aliased rounded rects, shadows & liquid glass cards
//! - `text*`: CJK width-aware wrapping + thin Linux PangoCairo / macOS CoreText
//! - `theme` / `model` / `layout` / `render`: unified declarative scene engine

pub mod anim;
pub mod canvas;
pub mod color;
pub mod glass;
pub mod layout;
mod layout_voice;
pub mod model;
pub mod render;
pub mod render_cache;
mod render_voice;
pub mod sdf;
pub mod siri_orb;
pub mod siri_wave;
pub mod text;
#[cfg(target_os = "macos")]
pub mod text_coretext;
pub mod text_fallback;
pub mod text_glyph_cache;
#[cfg(target_os = "linux")]
pub mod text_pango;
pub mod theme;

#[cfg(test)]
mod round2_tests;
#[cfg(test)]
mod scene_tests;
#[cfg(test)]
mod siri_tests;
