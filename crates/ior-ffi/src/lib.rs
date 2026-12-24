//! # ior-ffi (`ior_engine`)
//!
//! Cross-platform shared runtime, host controller, and C ABI v3 bridge
//! consumed by both the Linux fcitx5 C++ shell (`crates/fcitx5-addon/cpp`)
//! and the macOS InputMethodKit Swift shell (`crates/macos-imk`).
//!
//! # FFI contract
//!
//! - All exported symbols are prefixed `ior_` and declared in
//!   `include/ior_engine.h` (single source of truth for Linux and macOS).
//! - Engine state is opaque (`IorEngineC` in C). Obtain it from
//!   `ior_engine_new` or `ior_engine_new_with_dirs`, and release it with
//!   `ior_engine_free`; never free returned `const char*` values.
//! - Returned string pointers are UTF-8, NUL-terminated, and valid until
//!   the next `ior_*` call on the same engine.
//! - `IorEngine` is single-threaded (driven from the host main run loop);
//!   only `ior_host_voice_push_pcm` / `ior_host_voice_host_capture_eof`
//!   internally synchronize their PCM queue with a `Mutex`.
//! - Every entry point tolerates a null engine pointer cleanly.

mod config_patch;
pub mod config_store;
pub mod cui_bridge;
mod cui_cards;
pub mod engine_state;
pub mod ffi;
pub mod ffi_config;
pub mod ffi_config_store;
pub mod ffi_cui;
pub mod ffi_host;
pub mod ffi_lexicon;
pub mod ffi_lexicon_store;
pub mod ffi_opencoder;
pub mod ffi_userdict;
pub mod ffi_voice;
pub mod ffi_voice_polish;
pub mod ffi_width;
pub mod host_keys;
pub mod host_panel;
pub mod host_state;
pub mod keysym;
pub mod lexicon_store;
pub mod mmap_cache;
mod mmap_cache_os;
pub mod paths;
pub mod startup;
pub mod voice;

#[cfg(test)]
mod host_tests;
