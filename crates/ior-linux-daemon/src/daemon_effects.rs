//! Central effect dispatcher and helper routines for `daemon_run`.
//!
//! Routes [`ControllerEffect`] items to Wayland, Fcitx D-Bus, IBus D-Bus, XIM,
//! CUI presenter, SNI tray, `sys_loop` timers, and detached settings launchers.

use std::collections::HashMap;
use std::os::fd::RawFd;
use std::process::{Command, Stdio};

use ior_engine::{engine_state, mmap_cache, voice};

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController, FrontendKind, TimerKind};
use crate::ctl_ipc::{self, CtlCommand, CtlServer, StatusReport};
use crate::cui_presenter::{self, CuiPresenter};
use crate::daemon_x11_retry::{self, X11AttachState};
use crate::dbus_fcitx::{self, FcitxPortalState};
use crate::dbus_ffi::{self, DBusBus, DBUS_MESSAGE_TYPE_METHOD_CALL};
use crate::dbus_ibus::{self, IbusPortalState};
use crate::dbus_msg;
use crate::repeat_guard;
use crate::sys_loop::{self, LoopToken, SysLoop};
use crate::tray_sni::{self, TraySniState};
use crate::wl_session::{WlImMode, WlSession};
use crate::wl_session_route;
use crate::xim_server::{self, XimServer};

pub const TOK_SIGNAL: LoopToken = 1;
pub const TOK_WAYLAND: LoopToken = 2;
pub const TOK_X11_CUI: LoopToken = 3;
pub const TOK_XIM: LoopToken = 4;
pub const TOK_CTL_IPC: LoopToken = 5;
pub const TOK_TIMER_REPEAT: LoopToken = 10;
pub const TOK_TIMER_ANIM: LoopToken = 11;
pub const TOK_TIMER_VOICE: LoopToken = 12;
pub const TOK_TIMER_HINT: LoopToken = 13;
pub const TOK_TIMER_USERDB: LoopToken = 14;
pub const TOK_TIMER_VOICE_ERR: LoopToken = 15;
pub const TOK_TIMER_DBUS_TIMEOUT: LoopToken = 16;
pub const TOK_TIMER_X11_RETRY: LoopToken = 17;
pub const TOK_TIMER_IDLE_TRIM: LoopToken = 18;
pub const TOK_DBUS_BASE: LoopToken = 100;

/// One-shot idle delay (30s) before reclaiming dormant CUI/SHM/mmap working set.
pub const IDLE_TRIM_DELAY_MS: u64 = 30_000;

/// Full live runtime bundle owned by `run_daemon`.
pub struct DaemonRuntime {
    pub ev_loop: SysLoop,
    pub ctrl: DaemonController,
    pub wl: Option<Box<WlSession>>,
    pub wl_cui_attached: bool,
    pub cui: CuiPresenter,
    pub dbus: Option<Box<DBusBus>>,
    pub dbus_fds: HashMap<RawFd, u32>,
    pub fcitx: FcitxPortalState,
    pub ibus: IbusPortalState,
    pub tray: TraySniState,
    pub xim: Option<Box<XimServer>>,
    pub x11_attach: X11AttachState,
    pub idle_trim_armed: bool,
}

pub fn timer_token(kind: TimerKind) -> LoopToken {
    match kind {
        TimerKind::VoicePoll => TOK_TIMER_VOICE,
        TimerKind::HintClear => TOK_TIMER_HINT,
        TimerKind::UserdbSave => TOK_TIMER_USERDB,
        TimerKind::VoiceErrorDismiss => TOK_TIMER_VOICE_ERR,
    }
}

/// Synchronizes `libdbus` active watch fds with `sys_loop` epoll.
pub fn sync_dbus_watches(rt: &mut DaemonRuntime) {
    let Some(bus) = rt.dbus.as_mut() else {
        return;
    };
    if !bus.watches_dirty {
        return;
    }
    bus.watches_dirty = false;
    let desired: HashMap<RawFd, u32> = dbus_ffi::active_watch_fds(bus).into_iter().collect();
    let old_fds: Vec<RawFd> = rt.dbus_fds.keys().copied().collect();
    for fd in old_fds {
        if !desired.contains_key(&fd) {
            let _ = sys_loop::del_fd(&mut rt.ev_loop, fd);
            rt.dbus_fds.remove(&fd);
        }
    }
    for (fd, ev) in desired {
        let tok = TOK_DBUS_BASE + fd as u64;
        match rt.dbus_fds.get(&fd).copied() {
            None => {
                if sys_loop::add_fd(&mut rt.ev_loop, fd, ev, tok).is_ok() {
                    rt.dbus_fds.insert(fd, ev);
                }
            }
            Some(prev) if prev != ev => {
                let _ = sys_loop::mod_fd(&mut rt.ev_loop, fd, ev, tok);
                rt.dbus_fds.insert(fd, ev);
            }
            _ => {}
        }
    }
}

/// Synchronizes `libdbus` active timeouts with `TOK_TIMER_DBUS_TIMEOUT` on demand
/// (disarms completely when no timeout is enabled so idle wakeups stay 0 Hz).
pub fn sync_dbus_timeouts(rt: &mut DaemonRuntime) {
    let Some(bus) = rt.dbus.as_mut() else {
        return;
    };
    if !bus.timeouts_dirty {
        return;
    }
    bus.timeouts_dirty = false;
    match dbus_ffi::next_timeout_interval_ms(bus) {
        Some(ms) => {
            let _ = sys_loop::arm_oneshot_timer(&mut rt.ev_loop, TOK_TIMER_DBUS_TIMEOUT, ms);
        }
        None => {
            let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_DBUS_TIMEOUT);
        }
    }
}

/// Arms the one-shot idle memory trim timer with `delay_ms` (never periodic).
pub fn arm_idle_trim_with_delay(rt: &mut DaemonRuntime, delay_ms: u64) {
    if sys_loop::arm_oneshot_timer(&mut rt.ev_loop, TOK_TIMER_IDLE_TRIM, delay_ms.max(1)).is_ok() {
        rt.idle_trim_armed = true;
    }
}

/// Arms the default 30s one-shot idle memory trim timer.
pub fn arm_idle_trim(rt: &mut DaemonRuntime) {
    arm_idle_trim_with_delay(rt, IDLE_TRIM_DELAY_MS);
}

/// Disarms `TOK_TIMER_IDLE_TRIM` immediately on any user/CUI/voice activity
/// (skips `timerfd_settime` syscall when already disarmed).
pub fn disarm_idle_trim(rt: &mut DaemonRuntime) {
    if rt.idle_trim_armed {
        rt.idle_trim_armed = false;
        let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_IDLE_TRIM);
    }
}

/// Runs the one-shot idle memory reclaim sequence when the daemon is completely
/// quiescent: CUI buffers + text caches + non-busy SHM slots + read-only dict/LM
/// `MADV_DONTNEED` + `malloc_trim(0)`. Returns `true` when trim ran.
pub fn run_idle_memory_trim(rt: &mut DaemonRuntime) -> bool {
    rt.idle_trim_armed = false;
    if rt.cui.visible
        || rt.ctrl.panel_owner_ic.is_some()
        || voice::phase(&rt.ctrl.engine.voice) != voice::STATE_IDLE
    {
        return false;
    }
    let _ = cui_presenter::reclaim_idle_memory(&mut rt.cui, &mut rt.ctrl);
    rt.ctrl.engine.session.dict.advise_cold();
    if let Some(lm) = rt.ctrl.engine.session.lm.as_ref() {
        lm.advise_cold();
    }
    mmap_cache::trim_allocator();
    true
}

/// Executes a batch of [`ControllerEffect`]s across all active subsystems.
pub fn dispatch_effects(rt: &mut DaemonRuntime, effects: Vec<ControllerEffect>) {
    for eff in effects {
        match eff {
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::WaylandV1 | FrontendKind::WaylandV2,
                text,
            } => {
                disarm_idle_trim(rt);
                if let Some(sess) = rt.wl.as_mut() {
                    let mut tmp = Vec::new();
                    let kind = if sess.mode == WlImMode::V2 {
                        FrontendKind::WaylandV2
                    } else {
                        FrontendKind::WaylandV1
                    };
                    wl_session_route::apply_wayland_effects(
                        sess,
                        vec![ControllerEffect::CommitText {
                            ic,
                            frontend: kind,
                            text,
                        }],
                        &mut tmp,
                    );
                }
            }
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::DbusFcitx,
                text,
            } => {
                disarm_idle_trim(rt);
                if let Some(bus) = rt.dbus.as_ref() {
                    let _ = dbus_fcitx::apply_fcitx_effects(
                        bus,
                        &rt.fcitx,
                        vec![ControllerEffect::CommitText {
                            ic,
                            frontend: FrontendKind::DbusFcitx,
                            text,
                        }],
                    );
                }
            }
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::DbusIbus,
                text,
            } => {
                disarm_idle_trim(rt);
                if let Some(bus) = rt.dbus.as_ref() {
                    let _ = dbus_ibus::apply_ibus_effects(
                        bus,
                        &rt.ibus,
                        vec![ControllerEffect::CommitText {
                            ic,
                            frontend: FrontendKind::DbusIbus,
                            text,
                        }],
                    );
                }
            }
            ControllerEffect::CommitText {
                ic,
                frontend: FrontendKind::Xim,
                text,
            } => {
                disarm_idle_trim(rt);
                if let Some(xim) = rt.xim.as_ref() {
                    let _ = xim_server::apply_xim_effects(
                        xim,
                        vec![ControllerEffect::CommitText {
                            ic,
                            frontend: FrontendKind::Xim,
                            text,
                        }],
                    );
                }
            }
            ControllerEffect::ClearInlinePreedit { ic, frontend } => {
                clear_preedit_for(rt, ic, frontend);
            }
            ControllerEffect::PresentCui { ic } => {
                disarm_idle_trim(rt);
                if rt.cui.x11.is_none() && rt.ctrl.ics.get(&ic).is_some_and(|r| r.is_x11) {
                    let _ = daemon_x11_retry::try_attach_x11_subsystems(rt);
                }
                let now_ms = repeat_guard::monotonic_now_usec() / 1_000;
                let out = cui_presenter::present_for_ic(
                    &mut rt.cui,
                    &mut rt.ctrl,
                    ic,
                    rt.wl.as_deref(),
                    now_ms,
                );
                if let Some(ms) = out.next_anim_ms {
                    let _ = sys_loop::arm_oneshot_timer(&mut rt.ev_loop, TOK_TIMER_ANIM, ms);
                } else {
                    let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_ANIM);
                }
            }
            ControllerEffect::HideCui => {
                cui_presenter::hide_presenter(&mut rt.cui, &mut rt.ctrl);
                let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_ANIM);
                if rt.ctrl.panel_owner_ic.is_none()
                    && voice::phase(&rt.ctrl.engine.voice) == voice::STATE_IDLE
                {
                    arm_idle_trim(rt);
                }
            }
            ControllerEffect::ArmTimer { kind, delay_ms } => {
                let tok = timer_token(kind);
                if kind == TimerKind::VoicePoll {
                    disarm_idle_trim(rt);
                    let _ = sys_loop::arm_periodic_timer(&mut rt.ev_loop, tok, delay_ms);
                } else {
                    let _ = sys_loop::arm_oneshot_timer(&mut rt.ev_loop, tok, delay_ms);
                }
            }
            ControllerEffect::DisarmTimer { kind } => {
                let _ = sys_loop::disarm_timer(&mut rt.ev_loop, timer_token(kind));
            }
            ControllerEffect::UpdateTray(snap) => {
                if let Some(bus) = rt.dbus.as_ref() {
                    tray_sni::update_tray(bus, &mut rt.tray, snap);
                }
            }
            ControllerEffect::LaunchSettings { quick_add } => spawn_settings_tool(quick_add),
        }
    }
}

/// Builds a live JSON-serializable [`StatusReport`] from `rt`.
pub fn build_status_report(rt: &DaemonRuntime) -> StatusReport {
    let wl_mode = match rt.wl.as_ref().map(|w| w.mode) {
        Some(WlImMode::V2) => "wayland_v2",
        Some(WlImMode::V1) => "wayland_v1",
        _ => "none",
    };
    let snap = controller::tray_snapshot(&rt.ctrl);
    StatusReport {
        pid: std::process::id(),
        wayland_mode: wl_mode,
        dbus_fcitx: rt.fcitx.registered,
        dbus_ibus: rt.ibus.registered,
        xim_name: rt
            .xim
            .as_ref()
            .map_or_else(String::new, |x| x.xim_name.clone()),
        has_cui_wl: rt.cui.has_wayland,
        has_cui_x11: rt.cui.x11.is_some(),
        has_tray: rt.tray.registered,
        ascii_mode: snap.ascii_mode,
        full_width: snap.full_width,
        voice_phase: voice::phase(&rt.ctrl.engine.voice),
        opencoder_phase: 0,
        ic_count: rt.ctrl.ics.len(),
        focused_ic: rt.ctrl.focused_ic,
    }
}

/// Formats `StatusReport` directly for control IPC responses.
pub fn status_json(rt: &DaemonRuntime) -> String {
    ctl_ipc::format_status_json(&build_status_report(rt))
}

/// Drains queued D-Bus messages into Fcitx, IBus, and SNI tray handlers.
pub fn pump_dbus_inbox(rt: &mut DaemonRuntime) {
    let msgs = if let Some(bus) = rt.dbus.as_mut() {
        dbus_ffi::dispatch_pending(bus);
        dbus_ffi::drain_inbox(bus)
    } else {
        return;
    };
    let mut all_effs = Vec::new();
    for msg in msgs {
        let mut handled = false;
        if let Some(bus) = rt.dbus.as_ref() {
            let (h1, e1) =
                unsafe { dbus_fcitx::handle_message(bus, &mut rt.fcitx, &mut rt.ctrl, msg) };
            all_effs.extend(e1);
            handled |= h1;
            if !handled {
                let (h2, e2) =
                    unsafe { dbus_ibus::handle_message(bus, &mut rt.ibus, &mut rt.ctrl, msg) };
                all_effs.extend(e2);
                handled |= h2;
            }
            if !handled {
                let (h3, e3) =
                    unsafe { tray_sni::handle_message(bus, &mut rt.tray, &mut rt.ctrl, msg) };
                all_effs.extend(e3);
                handled |= h3;
            }
            if !handled {
                if let Some(api) = dbus_ffi::dbus_api() {
                    if unsafe { dbus_msg::msg_type(api, msg) == DBUS_MESSAGE_TYPE_METHOD_CALL } {
                        let _ = unsafe {
                            dbus_msg::send_unknown_method_error(bus, msg, "method not handled")
                        };
                    }
                }
            }
        }
        unsafe { dbus_ffi::unref_message(msg) };
    }
    dispatch_effects(rt, all_effs);
    if let Some(bus) = rt.dbus.as_ref() {
        dbus_ffi::dispatch_pending(bus);
    }
}

/// Feeds an epoll readiness event into `libdbus` and pumps resulting messages.
pub fn handle_dbus_ready(rt: &mut DaemonRuntime, fd: i32, events: u32) {
    if let Some(bus) = rt.dbus.as_mut() {
        dbus_ffi::handle_fd_ready(bus, fd, events);
    }
    pump_dbus_inbox(rt);
}

/// Accepts and serves pending Unix-socket control commands (`--status/--reload/--toggle/--doctor`).
pub fn handle_ctl_ready(rt: &mut DaemonRuntime, srv: &CtlServer) {
    for (stream, cmd) in ctl_ipc::accept_pending(srv) {
        match cmd {
            CtlCommand::Status => ctl_ipc::write_json_reply(stream, &status_json(rt)),
            CtlCommand::Reload => {
                let effs = controller::reload_config(&mut rt.ctrl);
                dispatch_effects(rt, effs);
                ctl_ipc::write_json_reply(stream, "{\"ok\":true,\"action\":\"reload\"}");
            }
            CtlCommand::Toggle => {
                let effs = controller::toggle_ascii_mode(&mut rt.ctrl);
                dispatch_effects(rt, effs);
                let ascii = engine_state::ascii_mode(&rt.ctrl.engine);
                ctl_ipc::write_json_reply(
                    stream,
                    &format!("{{\"ok\":true,\"action\":\"toggle\",\"ascii_mode\":{ascii}}}"),
                );
            }
            CtlCommand::Doctor => {
                let sock_path = srv.path.clone();
                let spawned = std::thread::Builder::new()
                    .name("ior-doctor".to_string())
                    .spawn(move || {
                        let rep =
                            ctl_ipc::collect_doctor_report_with_running(&sock_path, Some(true));
                        ctl_ipc::write_json_reply(stream, &ctl_ipc::format_doctor_json(&rep));
                    });
                if let Err(err) = spawned {
                    eprintln!("ior-daemon: doctor thread spawn failed: {err}");
                }
            }
            CtlCommand::Unknown(other) => {
                let msg = format!("unknown command: {other}");
                ctl_ipc::write_json_reply(stream, &ctl_ipc::format_error_json(&msg));
            }
        }
    }
}

fn clear_preedit_for(rt: &mut DaemonRuntime, ic: u64, frontend: FrontendKind) {
    let eff = vec![ControllerEffect::ClearInlinePreedit { ic, frontend }];
    match frontend {
        FrontendKind::WaylandV1 | FrontendKind::WaylandV2 => {
            if let Some(sess) = rt.wl.as_mut() {
                let mut tmp = Vec::new();
                wl_session_route::apply_wayland_effects(sess, eff, &mut tmp);
            }
        }
        FrontendKind::DbusFcitx => {
            if let Some(bus) = rt.dbus.as_ref() {
                let _ = dbus_fcitx::apply_fcitx_effects(bus, &rt.fcitx, eff);
            }
        }
        FrontendKind::DbusIbus => {
            if let Some(bus) = rt.dbus.as_ref() {
                let _ = dbus_ibus::apply_ibus_effects(bus, &rt.ibus, eff);
            }
        }
        FrontendKind::Xim => {}
    }
}

fn spawn_settings_tool(quick_add: bool) {
    let cmd = if quick_add { "ior-lex" } else { "ior-settings" };
    let args: &[&str] = if quick_add { &["quick-add"] } else { &[] };
    let _ = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
