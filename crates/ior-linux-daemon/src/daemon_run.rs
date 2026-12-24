//! Complete standalone `ior-daemon` main event loop assembling Wayland IM v1/v2,
//! D-Bus Fcitx & IBus Portals, XIM Server, CUI Presenter, SNI Tray, and Control IPC.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).

use std::collections::HashMap;
use std::env;
use std::process::ExitCode;

use crate::cli::DaemonConfig;
use crate::controller;
use crate::controller_types::ControllerEffect;
use crate::ctl_ipc::{self, CtlServer};
use crate::cui_presenter;
use crate::cui_wl;
use crate::cui_x11;
use crate::daemon_effects::{
    disarm_idle_trim, dispatch_effects, handle_ctl_ready, handle_dbus_ready, pump_dbus_inbox,
    run_idle_memory_trim, status_json, sync_dbus_timeouts, sync_dbus_watches, DaemonRuntime,
    TOK_CTL_IPC, TOK_DBUS_BASE, TOK_SIGNAL, TOK_TIMER_ANIM, TOK_TIMER_DBUS_TIMEOUT, TOK_TIMER_HINT,
    TOK_TIMER_IDLE_TRIM, TOK_TIMER_REPEAT, TOK_TIMER_USERDB, TOK_TIMER_VOICE, TOK_TIMER_VOICE_ERR,
    TOK_TIMER_X11_RETRY, TOK_WAYLAND, TOK_X11_CUI, TOK_XIM,
};
use crate::daemon_x11_retry;
use crate::dbus_fcitx;
use crate::dbus_ffi;
use crate::dbus_ibus;
use crate::instance_lock::{self, DEFAULT_REPLACE_TIMEOUT_MS};
use crate::repeat_guard;
use crate::sys_loop::{self, DaemonSignal, ReadyEvent, EPOLL_IN};
use crate::tray_sni;
use crate::wl_session::{self, SessionOut};
use crate::wl_session_route;
use crate::xim_server;

/// Runs the standalone Linux `ior-daemon` until `SIGINT`/`SIGTERM`.
pub fn run_daemon(cfg: DaemonConfig) -> ExitCode {
    let lock_path = instance_lock::default_lock_path();
    let _lock =
        match instance_lock::acquire_lock(&lock_path, cfg.replace, DEFAULT_REPLACE_TIMEOUT_MS) {
            Ok(l) => l,
            Err(err) => {
                eprintln!("ior-daemon: {err}");
                return ExitCode::from(1);
            }
        };

    let mut ev_loop = match sys_loop::new_loop() {
        Ok(l) => l,
        Err(err) => {
            eprintln!("ior-daemon: failed to create epoll loop: {err}");
            return ExitCode::from(1);
        }
    };
    if let Err(err) = sys_loop::install_signals(&mut ev_loop, TOK_SIGNAL) {
        eprintln!("ior-daemon: failed to install signalfd: {err}");
        return ExitCode::from(1);
    }

    let ctrl = controller::new_default_controller();

    let wl = match wl_session::connect_wayland() {
        Ok(sess) => {
            if let Some(fd) = wl_session::display_fd(&sess) {
                let _ = sys_loop::add_fd(&mut ev_loop, fd, EPOLL_IN, TOK_WAYLAND);
            }
            Some(sess)
        }
        Err(err) => {
            eprintln!("ior-daemon: wayland unavailable ({err}); continuing with X11/D-Bus");
            None
        }
    };

    let mut cui = cui_presenter::new_presenter();
    if let Some(x11) = cui_x11::init_cui_x11() {
        if let Some(fd) = cui_x11::cui_x11_fd(&x11) {
            let _ = sys_loop::add_fd(&mut ev_loop, fd, EPOLL_IN, TOK_X11_CUI);
        }
        cui_presenter::attach_x11(&mut cui, Some(x11));
    }

    let mut fcitx = dbus_fcitx::new_fcitx_portal();
    let mut ibus = dbus_ibus::new_ibus_portal();
    let mut tray = tray_sni::new_tray_sni();
    let dbus = if cfg.enable_dbus_fcitx || cfg.enable_dbus_ibus || cfg.enable_tray {
        match dbus_ffi::connect_session() {
            Ok(mut bus) => {
                if cfg.enable_dbus_fcitx {
                    if let Err(e) = dbus_fcitx::register_fcitx_portal(&mut bus, &mut fcitx) {
                        eprintln!("ior-daemon: fcitx portal skipped: {e}");
                    }
                }
                if cfg.enable_dbus_ibus {
                    if let Err(e) = dbus_ibus::register_ibus_portal(&mut bus, &mut ibus) {
                        eprintln!("ior-daemon: ibus portal skipped: {e}");
                    }
                }
                if cfg.enable_tray {
                    if let Err(e) = tray_sni::register_tray_sni(&mut bus, &mut tray) {
                        eprintln!("ior-daemon: tray SNI skipped: {e}");
                    }
                }
                Some(bus)
            }
            Err(err) => {
                eprintln!("ior-daemon: D-Bus unavailable ({err})");
                None
            }
        }
    } else {
        None
    };

    let xim = if cfg.enable_xim {
        let disp = env::var("DISPLAY").ok();
        let x = xim_server::init_xim_server(disp.as_deref(), &cfg.xim_name);
        if let Some(ref srv) = x {
            if let Some(fd) = xim_server::xim_fd(srv) {
                let _ = sys_loop::add_fd(&mut ev_loop, fd, EPOLL_IN, TOK_XIM);
            }
        }
        x
    } else {
        None
    };

    let sock_path = ctl_ipc::default_socket_path();
    let ctl = match ctl_ipc::bind_ctl_server(&sock_path) {
        Ok(srv) => {
            let _ = sys_loop::add_fd(&mut ev_loop, ctl_ipc::ctl_fd(&srv), EPOLL_IN, TOK_CTL_IPC);
            Some(srv)
        }
        Err(err) => {
            eprintln!("ior-daemon: control IPC unavailable ({err})");
            None
        }
    };

    let x11_attach = daemon_x11_retry::new_x11_attach_state(cfg.enable_xim, cfg.xim_name.clone());

    let mut rt = DaemonRuntime {
        ev_loop,
        ctrl,
        wl,
        wl_cui_attached: false,
        cui,
        dbus,
        dbus_fds: HashMap::new(),
        fcitx,
        ibus,
        tray,
        xim,
        x11_attach,
        idle_trim_armed: false,
    };
    let _ = daemon_x11_retry::try_attach_x11_subsystems(&mut rt);
    daemon_x11_retry::schedule_x11_retry_if_needed(&mut rt);
    sync_dbus_watches(&mut rt);
    sync_dbus_timeouts(&mut rt);

    let init_tray = ControllerEffect::UpdateTray(controller::tray_snapshot(&rt.ctrl));
    dispatch_effects(&mut rt, vec![init_tray]);
    pump_dbus_inbox(&mut rt);

    eprintln!("ior-daemon: ready {}", status_json(&rt));
    run_event_loop(&mut rt, ctl.as_ref());

    // Graceful ordered teardown: flush learned dict, destroy CUI BEFORE Wayland session.
    let _ = controller::flush_userdb(&mut rt.ctrl);
    cui_presenter::destroy_presenter(&mut rt.cui);
    if let Some(mut xim) = rt.xim.take() {
        xim_server::destroy_xim_server(&mut xim);
    }
    if let Some(mut bus) = rt.dbus.take() {
        dbus_ffi::disconnect_bus(&mut bus);
    }
    if let Some(mut sess) = rt.wl.take() {
        wl_session::destroy_session(&mut sess);
    }
    drop(ctl);
    ExitCode::SUCCESS
}

fn run_event_loop(rt: &mut DaemonRuntime, ctl: Option<&CtlServer>) {
    let mut ready: Vec<ReadyEvent> = Vec::with_capacity(32);
    loop {
        if let Some(sess) = rt.wl.as_ref() {
            wl_session::flush_display(sess);
        }
        if let Some(bus) = rt.dbus.as_ref() {
            dbus_ffi::dispatch_pending(bus);
        }
        sync_dbus_watches(rt);
        sync_dbus_timeouts(rt);
        if sys_loop::wait(&rt.ev_loop, -1, &mut ready).is_err() {
            break;
        }
        for &ev in &ready {
            if handle_ready_event(rt, ctl, ev) {
                return;
            }
        }
    }
}

/// Processes one ready epoll event; returns `true` when shutdown was requested.
fn handle_ready_event(rt: &mut DaemonRuntime, ctl: Option<&CtlServer>, ev: ReadyEvent) -> bool {
    match ev.token {
        TOK_SIGNAL => {
            while let Some(sig) = sys_loop::read_signal(&rt.ev_loop) {
                match sig {
                    DaemonSignal::Terminate => return true,
                    DaemonSignal::Reload => {
                        let effs = controller::reload_config(&mut rt.ctrl);
                        dispatch_effects(rt, effs);
                    }
                }
            }
        }
        TOK_WAYLAND => handle_wayland_ready(rt),
        TOK_X11_CUI => {
            if let Some(x11) = rt.cui.x11.as_mut() {
                if !cui_x11::dispatch_cui_x11(x11) {
                    if let Some(fd) = cui_x11::cui_x11_fd(x11) {
                        let _ = sys_loop::del_fd(&mut rt.ev_loop, fd);
                    }
                    rt.cui.x11 = None;
                }
            }
            let ptr_effs = cui_presenter::pump_pointer_events(&mut rt.cui, &mut rt.ctrl);
            dispatch_effects(rt, ptr_effs);
        }
        TOK_XIM => {
            if let Some(xim) = rt.xim.as_mut() {
                if !xim_server::dispatch_xim(xim) {
                    if let Some(fd) = xim_server::xim_fd(xim) {
                        let _ = sys_loop::del_fd(&mut rt.ev_loop, fd);
                    }
                    rt.xim = None;
                } else {
                    let effs = xim_server::pump_xim_events(xim, &mut rt.ctrl);
                    dispatch_effects(rt, effs);
                }
            }
        }
        TOK_CTL_IPC => {
            if let Some(srv) = ctl {
                handle_ctl_ready(rt, srv);
            }
        }
        TOK_TIMER_REPEAT => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_REPEAT) > 0 {
                let outs = if let Some(sess) = rt.wl.as_mut() {
                    let now = repeat_guard::monotonic_now_usec();
                    let pending = wl_session_route::has_pending_socket_input(sess);
                    wl_session_route::on_repeat_timer(sess, &mut rt.ctrl, now, pending)
                } else {
                    Vec::new()
                };
                consume_wl_session_outs(rt, outs);
            }
        }
        TOK_TIMER_ANIM => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_ANIM) > 0 {
                if let Some(ic) = rt.ctrl.panel_owner_ic.or(rt.ctrl.focused_ic) {
                    dispatch_effects(rt, vec![ControllerEffect::PresentCui { ic }]);
                }
            }
        }
        TOK_TIMER_VOICE => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_VOICE) > 0 {
                let effs = controller::poll_voice(&mut rt.ctrl);
                dispatch_effects(rt, effs);
            }
        }
        TOK_TIMER_HINT => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_HINT) > 0 {
                let effs = controller::clear_hint(&mut rt.ctrl);
                dispatch_effects(rt, effs);
            }
        }
        TOK_TIMER_USERDB => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_USERDB) > 0 {
                let _ = controller::flush_userdb(&mut rt.ctrl);
            }
        }
        TOK_TIMER_VOICE_ERR => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_VOICE_ERR) > 0 {
                let effs = controller::dismiss_voice_error(&mut rt.ctrl);
                dispatch_effects(rt, effs);
            }
        }
        TOK_TIMER_DBUS_TIMEOUT => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_DBUS_TIMEOUT) > 0 {
                if let Some(bus) = rt.dbus.as_mut() {
                    dbus_ffi::handle_timeouts(bus);
                }
            }
        }
        TOK_TIMER_X11_RETRY => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_X11_RETRY) > 0 {
                daemon_x11_retry::on_x11_retry_timer(rt);
            }
        }
        TOK_TIMER_IDLE_TRIM => {
            if sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_IDLE_TRIM) > 0 {
                let _ = run_idle_memory_trim(rt);
            }
        }
        tok if tok >= TOK_DBUS_BASE => {
            let fd = (tok - TOK_DBUS_BASE) as i32;
            handle_dbus_ready(rt, fd, ev.events);
        }
        _ => {}
    }
    false
}

fn handle_wayland_ready(rt: &mut DaemonRuntime) {
    let mut disconnected = false;
    let outs = if let Some(sess) = rt.wl.as_mut() {
        if !wl_session::dispatch_wayland_fd(sess) {
            disconnected = true;
            Vec::new()
        } else {
            if sess.negotiated && !rt.wl_cui_attached {
                unsafe { cui_presenter::attach_wayland(&mut rt.cui, sess) };
                rt.wl_cui_attached = true;
                sess.metrics_dirty = false;
                eprintln!(
                    "ior-daemon: wayland negotiated (mode={:?}, panel_v1={}, layer_shell={})",
                    sess.mode,
                    !sess.globals.input_panel_v1.is_null(),
                    !sess.globals.layer_shell_v1.is_null(),
                );
            } else if rt.wl_cui_attached && wl_session::sync_metrics_if_dirty(sess) {
                cui_presenter::sync_output_metrics(&mut rt.cui, sess);
            }
            wl_session_route::pump_im_events(sess, &mut rt.ctrl)
        }
    } else {
        Vec::new()
    };
    if disconnected {
        if let Some(ref sess) = rt.wl {
            if let Some(fd) = wl_session::display_fd(sess) {
                let _ = sys_loop::del_fd(&mut rt.ev_loop, fd);
            }
        }
        cui_wl::destroy_cui_wl(&mut rt.cui.wl);
        rt.cui.has_wayland = false;
        rt.wl_cui_attached = false;
        if let Some(mut sess) = rt.wl.take() {
            wl_session::destroy_session(&mut sess);
        }
        return;
    }
    consume_wl_session_outs(rt, outs);
    let ptr_effs = cui_presenter::pump_pointer_events(&mut rt.cui, &mut rt.ctrl);
    dispatch_effects(rt, ptr_effs);
}

fn consume_wl_session_outs(rt: &mut DaemonRuntime, outs: Vec<SessionOut>) {
    if !outs.is_empty() {
        disarm_idle_trim(rt);
    }
    let mut effs = Vec::new();
    for out in outs {
        match out {
            SessionOut::ArmRepeatMs(ms) => {
                let _ = sys_loop::arm_oneshot_timer(&mut rt.ev_loop, TOK_TIMER_REPEAT, ms);
            }
            SessionOut::DisarmRepeat => {
                let _ = sys_loop::disarm_timer(&mut rt.ev_loop, TOK_TIMER_REPEAT);
            }
            SessionOut::Effect(e) => effs.push(e),
            SessionOut::Committed(_)
            | SessionOut::ClearedInlinePreedit
            | SessionOut::ForwardedKey { .. } => {}
        }
    }
    dispatch_effects(rt, effs);
}
