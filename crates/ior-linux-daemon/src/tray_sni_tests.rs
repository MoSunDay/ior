//! Unit & isolated private `dbus-daemon` E2E tests for `tray_sni`
//! (ARGB32 icon rendering, menu click dispatch, SNI properties/GetLayout/Activate,
//! and automatic re-registration when `org.kde.StatusNotifierWatcher` restarts).

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{ControllerEffect, DaemonController};
use crate::dbus_ffi::{
    self, dbus_api, DBusBus, DBusMessage, DBUS_NAME_FLAG_REPLACE_EXISTING, DBUS_TYPE_STRUCT,
};
use crate::dbus_msg;
use crate::sys_ffi::{poll, PollFd, EPOLL_IN, POLLIN};
use crate::tray_sni::{
    self, DBUSMENU_IFACE, MENU_DELETE_MODE, MENU_FULL_WIDTH, MENU_PATH, MENU_PIN_MODE,
    MENU_QUICK_ADD, MENU_RELOAD, MENU_SETTINGS, MENU_TOGGLE_ASCII, SNI_IFACE, SNI_PATH,
    SNI_WATCHER_NAME,
};
use crate::tray_sni_encode::{render_tray_badge_argb, TRAY_ICON_SIZE};

struct PrivateBusGuard {
    child: Child,
    addr: String,
}

impl Drop for PrivateBusGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_private_dbus() -> Option<PrivateBusGuard> {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let mut line = String::new();
    let mut reader = BufReader::new(stdout);
    if reader.read_line(&mut line).ok()? == 0 {
        let _ = child.kill();
        return None;
    }
    let addr = line.trim().to_string();
    (!addr.is_empty()).then_some(PrivateBusGuard { child, addr })
}

fn test_controller() -> DaemonController {
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    controller::new_controller(engine)
}

fn pump_tray(
    bus: &mut DBusBus,
    st: &mut tray_sni::TraySniState,
    ctrl: &mut DaemonController,
    out_effects: &mut Vec<ControllerEffect>,
    timeout_ms: i32,
) {
    for &(fd, _) in &dbus_ffi::active_watch_fds(bus) {
        let mut pfd = PollFd {
            fd,
            events: POLLIN,
            revents: 0,
        };
        if unsafe { poll(&mut pfd, 1, timeout_ms) } > 0 {
            dbus_ffi::handle_fd_ready(bus, fd, EPOLL_IN);
        }
    }
    dbus_ffi::dispatch_pending(bus);
    for msg in dbus_ffi::drain_inbox(bus) {
        let (_, effs) = unsafe { tray_sni::handle_message(bus, st, ctrl, msg) };
        out_effects.extend(effs);
        unsafe { dbus_ffi::unref_message(msg) };
    }
}

#[test]
fn tray_argb32_badges_and_menu_click_routing() {
    let zh = render_tray_badge_argb(false);
    let en = render_tray_badge_argb(true);
    let expected = (TRAY_ICON_SIZE as usize) * (TRAY_ICON_SIZE as usize) * 4;
    assert_eq!(zh.len(), expected);
    assert_eq!(en.len(), expected);
    assert_ne!(zh, en, "ZH and EN tray badges must be visually distinct");
    assert!(zh.as_chunks::<4>().0.iter().any(|p| p[0] > 200));

    let mut ctrl = test_controller();
    assert!(!engine_state::ascii_mode(&ctrl.engine));
    let _ = tray_sni::dispatch_menu_click(&mut ctrl, MENU_TOGGLE_ASCII);
    assert!(engine_state::ascii_mode(&ctrl.engine));

    let fw = tray_sni::dispatch_menu_click(&mut ctrl, MENU_FULL_WIDTH);
    assert!(fw
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.full_width)));
    let pin = tray_sni::dispatch_menu_click(&mut ctrl, MENU_PIN_MODE);
    assert!(pin
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.pin_mode)));
    let del = tray_sni::dispatch_menu_click(&mut ctrl, MENU_DELETE_MODE);
    assert!(del
        .iter()
        .any(|e| matches!(e, ControllerEffect::UpdateTray(s) if s.delete_mode)));

    assert_eq!(
        tray_sni::dispatch_menu_click(&mut ctrl, MENU_SETTINGS),
        vec![ControllerEffect::LaunchSettings { quick_add: false }]
    );
    assert_eq!(
        tray_sni::dispatch_menu_click(&mut ctrl, MENU_QUICK_ADD),
        vec![ControllerEffect::LaunchSettings { quick_add: true }]
    );
    let _ = tray_sni::dispatch_menu_click(&mut ctrl, MENU_RELOAD);
}

#[test]
fn private_dbus_tray_sni_properties_menu_activate_and_watcher_reregister() {
    let Some(_guard) = spawn_private_dbus() else {
        return;
    };
    let Some(api) = dbus_api() else {
        return;
    };
    let mut srv = dbus_ffi::connect_address(&_guard.addr).expect("server connect");
    let mut tray = tray_sni::new_tray_sni();
    let bus_name = tray.bus_name.clone();
    // Register BEFORE any watcher exists -> must NOT block or fail!
    tray_sni::register_tray_sni(&mut srv, &mut tray).expect("register sni");
    let mut ctrl = test_controller();
    let mut collected = Vec::new();

    // Spawn mock m0-panel watcher + client inspector thread.
    let addr = _guard.addr.clone();
    let registered_items = Arc::new(Mutex::new(Vec::<String>::new()));
    let reg_clone = Arc::clone(&registered_items);
    let handle = std::thread::spawn(move || -> (u32, usize, String) {
        let mut watcher = dbus_ffi::connect_address(&addr).expect("watcher connect");
        dbus_ffi::enable_server_inbox(&mut watcher);
        dbus_ffi::request_name(&watcher, SNI_WATCHER_NAME, DBUS_NAME_FLAG_REPLACE_EXISTING)
            .expect("claim watcher");

        // Wait for tray_sni to notice NameOwnerChanged and auto-register!
        let wait_reg = Instant::now() + Duration::from_secs(2);
        while Instant::now() < wait_reg {
            for &(fd, _) in &dbus_ffi::active_watch_fds(&watcher) {
                let mut pfd = PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                };
                if unsafe { poll(&mut pfd, 1, 15) } > 0 {
                    dbus_ffi::handle_fd_ready(&mut watcher, fd, EPOLL_IN);
                }
            }
            dbus_ffi::dispatch_pending(&watcher);
            for m in dbus_ffi::drain_inbox(&mut watcher) {
                unsafe {
                    if dbus_msg::msg_member(api, m).as_deref() == Some("RegisterStatusNotifierItem")
                    {
                        if let Some(mut it) = dbus_msg::iter_init(api, m) {
                            if let Some(s) = dbus_msg::iter_read_string(api, &mut it) {
                                reg_clone.lock().unwrap().push(s);
                            }
                        }
                        let _ = dbus_msg::send_empty_reply(&watcher, m);
                    }
                    dbus_ffi::unref_message(m);
                }
            }
            if !reg_clone.lock().unwrap().is_empty() {
                break;
            }
        }

        let call = |path: &str, iface: &str, member: &str| -> *mut DBusMessage {
            unsafe {
                (api.message_new_method_call)(
                    CString::new(bus_name.as_str()).unwrap().as_ptr(),
                    CString::new(path).unwrap().as_ptr(),
                    CString::new(iface).unwrap().as_ptr(),
                    CString::new(member).unwrap().as_ptr(),
                )
            }
        };
        let rpc = |msg: *mut DBusMessage| -> *mut DBusMessage {
            let mut err = dbus_ffi::new_error();
            let rep = unsafe {
                (api.connection_send_with_reply_and_block)(watcher.conn, msg, 2000, &mut err)
            };
            unsafe { (api.message_unref)(msg) };
            assert!(
                !rep.is_null(),
                "rpc failed: {}",
                dbus_ffi::take_error_string(api, &mut err)
            );
            unsafe { (api.error_free)(&mut err) };
            rep
        };

        // 1) Properties.Get(SNI_IFACE, "Id") == "ior-daemon"
        let get_id = call(SNI_PATH, "org.freedesktop.DBus.Properties", "Get");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(get_id, &mut it);
            dbus_msg::append_string(api, &mut it, SNI_IFACE);
            dbus_msg::append_string(api, &mut it, "Id");
        }
        let rep = rpc(get_id);
        let id_str = unsafe {
            let mut it = dbus_msg::iter_init(api, rep).unwrap();
            let mut var = dbus_msg::new_iter();
            (api.message_iter_recurse)(&mut it, &mut var);
            let s = dbus_msg::iter_read_string(api, &mut var).unwrap();
            dbus_ffi::unref_message(rep);
            s
        };

        // 2) Activate(0, 0) toggles ASCII mode and bumps DBusMenu revision!
        let act = call(SNI_PATH, SNI_IFACE, "Activate");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(act, &mut it);
            dbus_msg::append_i32(api, &mut it, 0);
            dbus_msg::append_i32(api, &mut it, 0);
        }
        unsafe { dbus_ffi::unref_message(rpc(act)) };

        // 3) DBusMenu::GetLayout(0, -1, []) -> (revision >= 2, root struct with 8 children)
        let gl = call(MENU_PATH, DBUSMENU_IFACE, "GetLayout");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(gl, &mut it);
            dbus_msg::append_i32(api, &mut it, 0);
            dbus_msg::append_i32(api, &mut it, -1);
            let mut arr = dbus_msg::new_iter();
            (api.message_iter_open_container)(
                &mut it,
                dbus_ffi::DBUS_TYPE_ARRAY,
                c"s".as_ptr(),
                &mut arr,
            );
            (api.message_iter_close_container)(&mut it, &mut arr);
        }
        let gl_rep = rpc(gl);
        let (rev, child_count) = unsafe {
            let mut it = dbus_msg::iter_init(api, gl_rep).unwrap();
            let rev = dbus_msg::iter_read_u32(api, &mut it).unwrap();
            assert_eq!((api.message_iter_get_arg_type)(&mut it), DBUS_TYPE_STRUCT);
            let mut root = dbus_msg::new_iter();
            (api.message_iter_recurse)(&mut it, &mut root);
            let _ = dbus_msg::iter_read_i32(api, &mut root); // id=0
            let _ = (api.message_iter_next)(&mut root); // skip props
            let mut kids = dbus_msg::new_iter();
            (api.message_iter_recurse)(&mut root, &mut kids);
            let mut n = 0usize;
            while (api.message_iter_get_arg_type)(&mut kids) == dbus_ffi::DBUS_TYPE_VARIANT {
                n += 1;
                (api.message_iter_next)(&mut kids);
            }
            dbus_ffi::unref_message(gl_rep);
            (rev, n)
        };

        // 4) DBusMenu::Event(MENU_SETTINGS, "clicked", v(0), 0) -> LaunchSettings effect!
        let ev = call(MENU_PATH, DBUSMENU_IFACE, "Event");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(ev, &mut it);
            dbus_msg::append_i32(api, &mut it, MENU_SETTINGS);
            dbus_msg::append_string(api, &mut it, "clicked");
            let mut var = dbus_msg::new_iter();
            (api.message_iter_open_container)(
                &mut it,
                dbus_ffi::DBUS_TYPE_VARIANT,
                c"s".as_ptr(),
                &mut var,
            );
            dbus_msg::append_string(api, &mut var, "");
            (api.message_iter_close_container)(&mut it, &mut var);
            dbus_msg::append_u32(api, &mut it, 0);
        }
        unsafe { dbus_ffi::unref_message(rpc(ev)) };

        (rev, child_count, id_str)
    });

    let deadline = Instant::now() + Duration::from_secs(4);
    while !handle.is_finished() && Instant::now() < deadline {
        pump_tray(&mut srv, &mut tray, &mut ctrl, &mut collected, 10);
    }
    let (rev, child_count, id_str) = handle.join().expect("watcher/client ok");
    assert_eq!(id_str, "ior-daemon");
    assert!(rev >= 2, "Activate must bump DBusMenu revision");
    assert_eq!(child_count, 8);
    assert!(engine_state::ascii_mode(&ctrl.engine));
    assert!(collected.contains(&ControllerEffect::LaunchSettings { quick_add: false }));
    assert_eq!(
        registered_items.lock().unwrap().as_slice(),
        &[tray.bus_name.clone()]
    );
}
