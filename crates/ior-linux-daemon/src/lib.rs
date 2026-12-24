//! Standalone pure-Rust Linux input method daemon (`ior-daemon`).
//!
//! Zero third-party crates, zero `fcitx5` / `ibus-daemon` runtime dependency,
//! pure-functional module layout (`struct` + free functions, 0 `class`).
//! Directly embeds `ior_engine` (`crates/ior-ffi`) and `ior_cui` so Linux
//! mirrors `crates/macos-imk`'s standalone OS-shell architecture 1:1.

pub mod cli;
pub mod controller;
mod controller_actions;
pub mod controller_types;
#[cfg(target_os = "linux")]
pub mod ctl_ipc;
#[cfg(target_os = "linux")]
pub mod cui_anchor;
#[cfg(target_os = "linux")]
pub mod cui_presenter;
#[cfg(target_os = "linux")]
pub mod cui_wl;
#[cfg(target_os = "linux")]
mod cui_wl_cb;
#[cfg(target_os = "linux")]
mod cui_wl_ops;
#[cfg(target_os = "linux")]
pub mod cui_wl_shm;
#[cfg(target_os = "linux")]
pub mod cui_x11;
#[cfg(target_os = "linux")]
mod cui_x11_ffi;
#[cfg(target_os = "linux")]
mod cui_x11_ops;
#[cfg(target_os = "linux")]
mod daemon_effects;
#[cfg(target_os = "linux")]
pub mod daemon_run;
#[cfg(target_os = "linux")]
mod daemon_x11_retry;
#[cfg(target_os = "linux")]
mod dbus_api;
#[cfg(target_os = "linux")]
pub mod dbus_fcitx;
#[cfg(target_os = "linux")]
mod dbus_fcitx_xml;
#[cfg(target_os = "linux")]
pub mod dbus_ffi;
#[cfg(target_os = "linux")]
pub mod dbus_ibus;
#[cfg(target_os = "linux")]
mod dbus_ibus_xml;
#[cfg(target_os = "linux")]
mod dbus_msg;
#[cfg(target_os = "linux")]
pub mod instance_lock;
pub mod repeat_guard;
#[cfg(target_os = "linux")]
mod sys_ffi;
#[cfg(target_os = "linux")]
pub mod sys_loop;
#[cfg(target_os = "linux")]
pub mod tray_sni;
#[cfg(target_os = "linux")]
mod tray_sni_encode;
#[cfg(target_os = "linux")]
pub mod wl_im_proto;
#[cfg(target_os = "linux")]
pub mod wl_im_v1;
#[cfg(target_os = "linux")]
mod wl_im_v1_cb;
#[cfg(target_os = "linux")]
pub mod wl_im_v2;
#[cfg(target_os = "linux")]
mod wl_im_v2_cb;
#[cfg(target_os = "linux")]
pub mod wl_proto;
#[cfg(target_os = "linux")]
pub mod wl_session;
#[cfg(target_os = "linux")]
mod wl_session_cb;
#[cfg(target_os = "linux")]
pub mod wl_session_route;
#[cfg(target_os = "linux")]
pub mod wl_vkey;
#[cfg(target_os = "linux")]
mod xim_cb;
#[cfg(target_os = "linux")]
pub mod xim_ffi;
#[cfg(target_os = "linux")]
pub mod xim_server;
#[cfg(target_os = "linux")]
pub mod xkb;

#[cfg(test)]
mod controller_tests;
#[cfg(all(test, target_os = "linux"))]
mod ctl_ipc_tests;
#[cfg(all(test, target_os = "linux"))]
mod cui_presenter_tests;
#[cfg(all(test, target_os = "linux"))]
mod cui_wl_tests;
#[cfg(all(test, target_os = "linux"))]
mod cui_x11_tests;
#[cfg(all(test, target_os = "linux"))]
mod dbus_fcitx_tests;
#[cfg(all(test, target_os = "linux"))]
mod dbus_ibus_tests;
#[cfg(all(test, target_os = "linux"))]
mod loop_tests;
#[cfg(all(test, target_os = "linux"))]
mod tray_sni_tests;
#[cfg(all(test, target_os = "linux"))]
mod wl_im_v1_tests;
#[cfg(all(test, target_os = "linux"))]
mod wl_im_v2_tests;
#[cfg(all(test, target_os = "linux"))]
mod wl_proto_tests;
#[cfg(all(test, target_os = "linux"))]
mod wl_session_tests;
#[cfg(all(test, target_os = "linux"))]
mod xim_tests;
