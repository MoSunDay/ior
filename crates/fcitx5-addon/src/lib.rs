//! # fcitx5-ior
//!
//! Linux fcitx5 host adapter for `ior`. All platform-independent runtime,
//! host controller, voice session management, and C ABI symbols now live
//! in `crates/ior-ffi` (`ior_engine`) so Linux (`cpp/`) and macOS
//! (`crates/macos-imk`) share a single implementation.

pub use ior_engine::*;
