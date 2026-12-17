//! Cua-aligned native Rust Computer Use CLI library (`ior-desktop`).
//!
//! Pure functional architecture (zero `class`, zero third-party crates):
//! - `json`: zero-dep JSON AST, parser, and serializer
//! - `input_parse`: pure mouse/key/point/region/coord-space parsing helpers
//! - `wl_*`: Linux Wayland foreign-toplevel, xdg-output, virtual-pointer, virtual-keyboard
//! - `a11y*`: Linux AT-SPI2 native C-ABI (`dlopen("libatspi.so.0")`) tree & background actions
//! - `cairo_grid` & `vision`: 1:1 logical screenshot, coordinate grid, Set-of-Marks & multimodal `see`
//! - `batch`, `cua_call`, `meta`, `app_launch`: single-session batch, Cua `call`, `doctor`, `state`

pub mod a11y;
pub mod a11y_cache;
pub mod a11y_cli;
#[cfg(target_os = "linux")]
pub mod a11y_ffi;
pub mod app_launch;
pub mod batch;
#[cfg(target_os = "linux")]
pub mod cairo_ffi;
pub mod cairo_grid;
pub mod cua_call;
pub mod cua_call_map;
pub mod input_parse;
pub mod json;
pub mod meta;
pub mod tray;
#[cfg(target_os = "linux")]
pub mod tray_dbus;
pub mod vision;
#[cfg(target_os = "linux")]
pub mod wl_display;
#[cfg(target_os = "linux")]
pub mod wl_ffi;
#[cfg(target_os = "linux")]
pub mod wl_keyboard;
#[cfg(target_os = "linux")]
pub mod wl_keyboard_cli;
#[cfg(target_os = "linux")]
pub mod wl_pointer;
#[cfg(target_os = "linux")]
pub mod wl_pointer_cli;
#[cfg(target_os = "linux")]
pub mod wl_screen;
#[cfg(target_os = "linux")]
pub mod wl_windows;
#[cfg(target_os = "linux")]
pub mod wl_xkb;

#[cfg(not(target_os = "linux"))]
pub mod platform_stub;

#[cfg(test)]
mod tests;
