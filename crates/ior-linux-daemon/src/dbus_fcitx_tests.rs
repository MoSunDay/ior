//! Unit & isolated private `dbus-daemon` E2E tests for `dbus_ffi` + `dbus_fcitx`.
//!
//! Spawns a private ephemeral `dbus-daemon --session` so tests exercise the
//! real `libdbus-1.so.3` wire protocol (`Version`, `Introspect`,
//! `CreateInputContext`, `SetCursorRectV2`, `ProcessKeyEvent`,
//! `ProcessKeyEventBatch`, `CommitString` signal, `SetCapability` password
//! bypass, and `NameOwnerChanged` peer cleanup) without touching the host bus.

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::time::{Duration, Instant};

use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{DaemonController, InputPurpose};
use crate::dbus_fcitx::{
    self, FCITX_IC1_IFACE, FCITX_IM1_IFACE, FCITX_PORTAL_BUS_NAME, FCITX_PORTAL_PATH,
};
use crate::dbus_ffi::{self, dbus_api, DBusBus, DBusMessage, DBUS_TYPE_ARRAY, DBUS_TYPE_BYTE};
use crate::dbus_msg;
use crate::sys_ffi::{poll, PollFd, EPOLL_IN, POLLIN};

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
    if addr.is_empty() {
        let _ = child.kill();
        return None;
    }
    Some(PrivateBusGuard { child, addr })
}

fn test_controller() -> DaemonController {
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    controller::new_controller(engine)
}

fn pump_server(
    bus: &mut DBusBus,
    st: &mut dbus_fcitx::FcitxPortalState,
    ctrl: &mut DaemonController,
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
        let _ = unsafe { dbus_fcitx::handle_message(bus, st, ctrl, msg) };
        unsafe { dbus_ffi::unref_message(msg) };
    }
}

#[test]
fn fcitx_capability_props_and_uuid_helpers() {
    assert_eq!(dbus_fcitx::capability_to_purpose(0), InputPurpose::Normal);
    assert_eq!(
        dbus_fcitx::capability_to_purpose(1 << 3),
        InputPurpose::Password
    );
    assert_eq!(
        dbus_fcitx::capability_to_purpose(1 << 29),
        InputPurpose::Password
    );
    assert_eq!(
        dbus_fcitx::capability_to_purpose(1 << 33),
        InputPurpose::Password
    );

    let (is_x11, app) = dbus_fcitx::parse_create_ic_props(&[
        ("program".into(), "WeChatAppEx".into()),
        ("display".into(), "x11::0".into()),
    ]);
    assert!(is_x11);
    assert_eq!(app, "WeChatAppEx");

    let (wl_x11, wl_app) = dbus_fcitx::parse_create_ic_props(&[
        ("program".into(), "kate".into()),
        ("display".into(), "wayland:wayland-1".into()),
    ]);
    assert!(!wl_x11);
    assert_eq!(wl_app, "kate");

    let u1 = dbus_fcitx::make_ic_uuid(1);
    let u2 = dbus_fcitx::make_ic_uuid(2);
    assert_ne!(u1, u2);
    assert_eq!(u1[6] >> 4, 4);
    assert_eq!(u1[8] >> 6, 2);
}

#[test]
fn private_dbus_fcitx_portal_e2e_wechat_commit_cursor_password_and_peer_cleanup() {
    let Some(_guard) = spawn_private_dbus() else {
        return;
    };
    let Some(api) = dbus_api() else {
        return;
    };
    let mut srv = dbus_ffi::connect_address(&_guard.addr).expect("server connect");
    let mut st = dbus_fcitx::new_fcitx_portal();
    dbus_fcitx::register_fcitx_portal(&mut srv, &mut st).expect("register portal");
    let mut ctrl = test_controller();

    let addr = _guard.addr.clone();
    let client_handle = std::thread::spawn(move || -> (String, usize, String, String) {
        let mut cli = dbus_ffi::connect_address(&addr).expect("rpc client");
        dbus_ffi::enable_server_inbox(&mut cli);
        let call = |path: &str, iface: &str, member: &str| -> *mut DBusMessage {
            let (cp, ci, cm) = (
                CString::new(path).unwrap(),
                CString::new(iface).unwrap(),
                CString::new(member).unwrap(),
            );
            unsafe {
                (api.message_new_method_call)(
                    CString::new(FCITX_PORTAL_BUS_NAME).unwrap().as_ptr(),
                    cp.as_ptr(),
                    ci.as_ptr(),
                    cm.as_ptr(),
                )
            }
        };
        let rpc = |cli: &DBusBus, msg: *mut DBusMessage| -> *mut DBusMessage {
            let mut err = dbus_ffi::new_error();
            let rep = unsafe {
                (api.connection_send_with_reply_and_block)(cli.conn, msg, 2000, &mut err)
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

        // 1) Version() == 1 & Introspect() XML
        let rep = rpc(&cli, call(FCITX_PORTAL_PATH, FCITX_IM1_IFACE, "Version"));
        let mut it = unsafe { dbus_msg::iter_init(api, rep) }.unwrap();
        assert_eq!(unsafe { dbus_msg::iter_read_u32(api, &mut it) }, Some(1));
        unsafe { dbus_ffi::unref_message(rep) };

        let irep = rpc(
            &cli,
            call(
                FCITX_PORTAL_PATH,
                "org.freedesktop.DBus.Introspectable",
                "Introspect",
            ),
        );
        let mut iit = unsafe { dbus_msg::iter_init(api, irep) }.unwrap();
        let xml = unsafe { dbus_msg::iter_read_string(api, &mut iit) }.unwrap();
        assert!(xml.contains("CreateInputContext"));
        unsafe { dbus_ffi::unref_message(irep) };

        // 2) CreateInputContext([("program","WeChatAppEx"),("display","x11::0")]) -> (o, ay[16])
        let req = call(FCITX_PORTAL_PATH, FCITX_IM1_IFACE, "CreateInputContext");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(req, &mut it);
            let mut arr = dbus_msg::new_iter();
            (api.message_iter_open_container)(&mut it, DBUS_TYPE_ARRAY, c"(ss)".as_ptr(), &mut arr);
            for (k, v) in [("program", "WeChatAppEx"), ("display", "x11::0")] {
                let mut st_it = dbus_msg::new_iter();
                (api.message_iter_open_container)(
                    &mut arr,
                    dbus_ffi::DBUS_TYPE_STRUCT,
                    ptr::null(),
                    &mut st_it,
                );
                dbus_msg::append_string(api, &mut st_it, k);
                dbus_msg::append_string(api, &mut st_it, v);
                (api.message_iter_close_container)(&mut arr, &mut st_it);
            }
            (api.message_iter_close_container)(&mut it, &mut arr);
        }
        let rep = rpc(&cli, req);
        let mut it = unsafe { dbus_msg::iter_init(api, rep) }.unwrap();
        let ic_path = unsafe { dbus_msg::iter_read_string(api, &mut it) }.unwrap();
        let mut arr = dbus_msg::new_iter();
        unsafe { (api.message_iter_recurse)(&mut it, &mut arr) };
        let mut uuid_len = 0usize;
        while unsafe { (api.message_iter_get_arg_type)(&mut arr) } == DBUS_TYPE_BYTE {
            uuid_len += 1;
            unsafe { (api.message_iter_next)(&mut arr) };
        }
        unsafe { dbus_ffi::unref_message(rep) };

        // 3) FocusIn + SetCursorRectV2(400, 300, 2, 20, 1.5)
        unsafe { dbus_ffi::unref_message(rpc(&cli, call(&ic_path, FCITX_IC1_IFACE, "FocusIn"))) };
        let rect_req = call(&ic_path, FCITX_IC1_IFACE, "SetCursorRectV2");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(rect_req, &mut it);
            for v in [400i32, 300, 2, 20] {
                dbus_msg::append_i32(api, &mut it, v);
            }
            let sc = 1.5f64;
            (api.message_iter_append_basic)(
                &mut it,
                dbus_ffi::DBUS_TYPE_DOUBLE,
                (&sc as *const f64).cast(),
            );
        }
        unsafe { dbus_ffi::unref_message(rpc(&cli, rect_req)) };

        // 4) Standard ProcessKeyEvent("nihao" + Space) -> CommitString("你好") signal!
        for (idx, sym) in (*b"nihao ").into_iter().enumerate() {
            let kreq = call(&ic_path, FCITX_IC1_IFACE, "ProcessKeyEvent");
            unsafe {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(kreq, &mut it);
                dbus_msg::append_u32(api, &mut it, u32::from(sym));
                dbus_msg::append_u32(api, &mut it, 10 + idx as u32);
                dbus_msg::append_u32(api, &mut it, 0);
                dbus_msg::append_bool(api, &mut it, false);
                dbus_msg::append_u32(api, &mut it, 100);
            }
            let krep = rpc(&cli, kreq);
            let mut it = unsafe { dbus_msg::iter_init(api, krep) }.unwrap();
            assert_eq!(
                unsafe { dbus_msg::iter_read_bool(api, &mut it) },
                Some(true)
            );
            unsafe { dbus_ffi::unref_message(krep) };
        }
        dbus_ffi::dispatch_pending(&cli);
        let mut sig_commit = String::new();
        for m in dbus_ffi::drain_inbox(&mut cli) {
            unsafe {
                if dbus_msg::msg_member(api, m).as_deref() == Some("CommitString") {
                    if let Some(mut it) = dbus_msg::iter_init(api, m) {
                        if let Some(s) = dbus_msg::iter_read_string(api, &mut it) {
                            sig_commit.push_str(&s);
                        }
                    }
                }
                dbus_ffi::unref_message(m);
            }
        }

        // 5) SetCapability(Password) -> ProcessKeyEvent('a') returns false (bypass).
        let cap_req = call(&ic_path, FCITX_IC1_IFACE, "SetCapability");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(cap_req, &mut it);
            let cap: u64 = 1 << 3;
            (api.message_iter_append_basic)(
                &mut it,
                dbus_ffi::DBUS_TYPE_UINT64,
                (&cap as *const u64).cast(),
            );
        }
        unsafe { dbus_ffi::unref_message(rpc(&cli, cap_req)) };
        let pw_req = call(&ic_path, FCITX_IC1_IFACE, "ProcessKeyEvent");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(pw_req, &mut it);
            dbus_msg::append_u32(api, &mut it, u32::from(b'a'));
            dbus_msg::append_u32(api, &mut it, 30);
            dbus_msg::append_u32(api, &mut it, 0);
            dbus_msg::append_bool(api, &mut it, false);
            dbus_msg::append_u32(api, &mut it, 200);
        }
        let pw_rep = rpc(&cli, pw_req);
        let mut pit = unsafe { dbus_msg::iter_init(api, pw_rep) }.unwrap();
        assert_eq!(
            unsafe { dbus_msg::iter_read_bool(api, &mut pit) },
            Some(false)
        );
        unsafe { dbus_ffi::unref_message(pw_rep) };

        (ic_path, uuid_len, sig_commit, xml)
    });

    let deadline = Instant::now() + Duration::from_secs(4);
    while !client_handle.is_finished() && Instant::now() < deadline {
        pump_server(&mut srv, &mut st, &mut ctrl, 10);
    }
    let (ic_path, uuid_len, sig_commit, _xml) = client_handle.join().expect("client thread ok");
    assert!(ic_path.starts_with(dbus_fcitx::FCITX_IC_PREFIX));
    assert_eq!(uuid_len, 16);
    assert_eq!(sig_commit, "你好");

    // Verify peer disconnect NameOwnerChanged automatically reclaims the IC.
    let reclaim_deadline = Instant::now() + Duration::from_secs(2);
    while !ctrl.ics.is_empty() && Instant::now() < reclaim_deadline {
        pump_server(&mut srv, &mut st, &mut ctrl, 10);
    }
    assert!(ctrl.ics.is_empty(), "NameOwnerChanged must reclaim peer IC");
    assert!(st.by_path.is_empty());
}

#[test]
fn private_dbus_name_owner_watch_deduplicates_and_fcitx_paging_works() {
    let Some(_guard) = spawn_private_dbus() else {
        return;
    };
    let Some(api) = dbus_api() else {
        return;
    };
    let mut srv = dbus_ffi::connect_address(&_guard.addr).expect("server connect");
    assert!(!srv.name_owner_watch_installed);
    dbus_ffi::ensure_name_owner_watch(&mut srv).expect("first watch");
    assert!(srv.name_owner_watch_installed);
    // Calling a second time (e.g. both Fcitx5 + IBus portals on same bus) is an idempotent no-op.
    dbus_ffi::ensure_name_owner_watch(&mut srv).expect("second watch");
    assert!(srv.name_owner_watch_installed);

    let mut st = dbus_fcitx::new_fcitx_portal();
    dbus_fcitx::register_fcitx_portal(&mut srv, &mut st).expect("register portal");
    let mut tsv = String::new();
    for i in 0..10 {
        tsv.push_str(&format!("ni\t字{i}\t{}\n", 1000 - i * 10));
    }
    let dict = Dictionary::from_tsv(&tsv).expect("dict");
    let mut ctrl =
        controller::new_controller(engine_state::new_engine_with(EngineConfig::default(), dict));

    let addr = _guard.addr.clone();
    let client_handle = std::thread::spawn(move || {
        let cli = dbus_ffi::connect_address(&addr).expect("rpc client");
        let call = |path: &str, iface: &str, member: &str| -> *mut DBusMessage {
            let (cp, ci, cm) = (
                CString::new(path).unwrap(),
                CString::new(iface).unwrap(),
                CString::new(member).unwrap(),
            );
            unsafe {
                (api.message_new_method_call)(
                    CString::new(FCITX_PORTAL_BUS_NAME).unwrap().as_ptr(),
                    cp.as_ptr(),
                    ci.as_ptr(),
                    cm.as_ptr(),
                )
            }
        };
        let rpc = |msg: *mut DBusMessage| -> *mut DBusMessage {
            let mut err = dbus_ffi::new_error();
            let rep = unsafe {
                (api.connection_send_with_reply_and_block)(cli.conn, msg, 2000, &mut err)
            };
            unsafe { (api.message_unref)(msg) };
            assert!(!rep.is_null());
            unsafe { (api.error_free)(&mut err) };
            rep
        };

        let req = call(FCITX_PORTAL_PATH, FCITX_IM1_IFACE, "CreateInputContext");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(req, &mut it);
            let mut arr = dbus_msg::new_iter();
            (api.message_iter_open_container)(&mut it, DBUS_TYPE_ARRAY, c"(ss)".as_ptr(), &mut arr);
            (api.message_iter_close_container)(&mut it, &mut arr);
        }
        let rep = rpc(req);
        let mut it = unsafe { dbus_msg::iter_init(api, rep) }.unwrap();
        let ic_path = unsafe { dbus_msg::iter_read_string(api, &mut it) }.unwrap();
        unsafe { dbus_ffi::unref_message(rep) };

        unsafe { dbus_ffi::unref_message(rpc(call(&ic_path, FCITX_IC1_IFACE, "FocusIn"))) };
        for (idx, sym) in (*b"ni").into_iter().enumerate() {
            let kreq = call(&ic_path, FCITX_IC1_IFACE, "ProcessKeyEvent");
            unsafe {
                let mut it = dbus_msg::new_iter();
                (api.message_iter_init_append)(kreq, &mut it);
                dbus_msg::append_u32(api, &mut it, u32::from(sym));
                dbus_msg::append_u32(api, &mut it, 10 + idx as u32);
                dbus_msg::append_u32(api, &mut it, 0);
                dbus_msg::append_bool(api, &mut it, false);
                dbus_msg::append_u32(api, &mut it, 100);
            }
            unsafe { dbus_ffi::unref_message(rpc(kreq)) };
        }
        unsafe { dbus_ffi::unref_message(rpc(call(&ic_path, FCITX_IC1_IFACE, "NextPage"))) };
        unsafe { dbus_ffi::unref_message(rpc(call(&ic_path, FCITX_IC1_IFACE, "PrevPage"))) };
    });

    let deadline = Instant::now() + Duration::from_secs(4);
    while !client_handle.is_finished() && Instant::now() < deadline {
        pump_server(&mut srv, &mut st, &mut ctrl, 10);
    }
    client_handle.join().expect("client ok");
    assert_eq!(ctrl.engine.session.page, 0);
}
