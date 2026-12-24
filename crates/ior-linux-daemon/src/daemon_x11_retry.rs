//! Bounded zero-subprocess X11/XWayland late-attach & recovery helper.
//!
//! When `ior-daemon` starts early during Wayland boot before XWayland brings up
//! `/tmp/.X11-unix/X0` (or exports `DISPLAY`), this helper probes live X11
//! sockets with bounded exponential backoff (`500ms -> 8s`, max 6 attempts) and
//! stops completely once attached or exhausted (0 Hz idle wakeups).

use std::env;
use std::fs;
use std::path::Path;

use crate::cui_presenter;
use crate::cui_x11;
use crate::daemon_effects::{DaemonRuntime, TOK_TIMER_X11_RETRY, TOK_X11_CUI, TOK_XIM};
use crate::sys_loop::{self, EPOLL_IN};
use crate::xim_server;

/// Bounded retry delays in milliseconds (~15.5 s total boot window).
pub const X11_RETRY_DELAYS_MS: &[u64] = &[500, 1_000, 2_000, 4_000, 8_000];

/// Tracks X11 CUI / XIM deferred attachment without spinning while idle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X11AttachState {
    pub enable_xim: bool,
    pub xim_name: String,
    pub next_attempt: usize,
    pub timer_armed: bool,
}

/// Initializes deferred X11/XIM attach tracking from startup config.
pub fn new_x11_attach_state(enable_xim: bool, xim_name: String) -> X11AttachState {
    X11AttachState {
        enable_xim,
        xim_name,
        next_attempt: 0,
        timer_armed: false,
    }
}

/// Pure helper selecting the next backoff delay (or `None` when retries are done).
pub fn next_retry_delay_ms(attempt_idx: usize) -> Option<u64> {
    X11_RETRY_DELAYS_MS.get(attempt_idx).copied()
}

/// Discovers candidate X11 display names (`DISPLAY` env first, then live
/// `/tmp/.X11-unix/X<n>` Unix sockets sorted numerically, zero subprocesses).
pub fn discover_x11_displays() -> Vec<String> {
    discover_x11_displays_in(
        env::var("DISPLAY").ok().as_deref(),
        Path::new("/tmp/.X11-unix"),
    )
}

/// Pure testable implementation of [`discover_x11_displays`].
pub fn discover_x11_displays_in(env_display: Option<&str>, socket_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(d) = env_display.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(d.to_string());
    }
    let Ok(entries) = fs::read_dir(socket_dir) else {
        return out;
    };
    let mut nums: Vec<u32> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_str()?;
            let rest = s.strip_prefix('X')?;
            rest.parse::<u32>().ok()
        })
        .collect();
    nums.sort_unstable();
    nums.dedup();
    for n in nums {
        let disp = format!(":{n}");
        if !out.iter().any(|existing| existing == &disp) {
            out.push(disp);
        }
    }
    out
}

/// True when X11 CUI or configured XIM is still missing and worth attaching.
pub fn needs_x11_attach(rt: &DaemonRuntime) -> bool {
    rt.cui.x11.is_none() || (rt.x11_attach.enable_xim && rt.xim.is_none())
}

/// Attempts non-blocking attachment of missing X11 CUI and/or XIM backends.
/// Returns `true` if any backend newly attached.
pub fn try_attach_x11_subsystems(rt: &mut DaemonRuntime) -> bool {
    if !needs_x11_attach(rt) {
        disarm_retry_timer(rt);
        return false;
    }
    let candidates = discover_x11_displays();
    let mut attached_any = false;
    for disp in candidates {
        if rt.cui.x11.is_none() {
            if let Some(x11) = cui_x11::init_cui_x11_for_display(Some(&disp)) {
                if let Some(fd) = cui_x11::cui_x11_fd(&x11) {
                    let _ = sys_loop::add_fd(&mut rt.ev_loop, fd, EPOLL_IN, TOK_X11_CUI);
                }
                cui_presenter::attach_x11(&mut rt.cui, Some(x11));
                attached_any = true;
            }
        }
        if rt.x11_attach.enable_xim && rt.xim.is_none() {
            if let Some(srv) = xim_server::init_xim_server(Some(&disp), &rt.x11_attach.xim_name) {
                if let Some(fd) = xim_server::xim_fd(&srv) {
                    let _ = sys_loop::add_fd(&mut rt.ev_loop, fd, EPOLL_IN, TOK_XIM);
                }
                rt.xim = Some(srv);
                attached_any = true;
            }
        }
        if !needs_x11_attach(rt) {
            break;
        }
    }
    if !needs_x11_attach(rt) {
        disarm_retry_timer(rt);
    }
    attached_any
}

/// Schedules the next bounded one-shot retry timer if X11/XIM is still missing.
pub fn schedule_x11_retry_if_needed(rt: &mut DaemonRuntime) {
    if !needs_x11_attach(rt) {
        disarm_retry_timer(rt);
        return;
    }
    if let Some(delay_ms) = next_retry_delay_ms(rt.x11_attach.next_attempt) {
        rt.x11_attach.next_attempt += 1;
        if sys_loop::arm_oneshot_timer(&mut rt.ev_loop, TOK_TIMER_X11_RETRY, delay_ms).is_ok() {
            rt.x11_attach.timer_armed = true;
        }
    } else {
        disarm_retry_timer(rt);
    }
}

/// Handles `TOK_TIMER_X11_RETRY` expiration: probes once and schedules next step if needed.
pub fn on_x11_retry_timer(rt: &mut DaemonRuntime) {
    rt.x11_attach.timer_armed = false;
    let newly = try_attach_x11_subsystems(rt);
    if newly {
        eprintln!(
            "ior-daemon: late-attached X11/XIM {}",
            crate::daemon_effects::status_json(rt)
        );
    }
    if needs_x11_attach(rt) {
        schedule_x11_retry_if_needed(rt);
    }
}

fn disarm_retry_timer(rt: &mut DaemonRuntime) {
    if rt.x11_attach.timer_armed {
        let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_X11_RETRY);
        rt.x11_attach.timer_armed = false;
    }
}
