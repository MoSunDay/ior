//! Unit & isolated private `dbus-daemon` E2E tests for `dbus_ibus`
//! (verifying coexistence with `dbus_fcitx` on one shared `DBusBus`,
//! `IBusText` `(sa{sv}sv)` variant decoding, `IBUS_RELEASE_MASK`, password/PIN
//! `SetContentType` bypass, and `NameOwnerChanged` peer cleanup).

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use ::voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};
use engine_core::config::EngineConfig;
use engine_core::dict::Dictionary;
use ior_engine::engine_state;

use crate::controller;
use crate::controller_types::{DaemonController, InputPurpose};
use crate::dbus_fcitx;
use crate::dbus_ffi::{self, dbus_api, DBusBus, DBusMessage, DBUS_TYPE_STRUCT, DBUS_TYPE_VARIANT};
use crate::dbus_ibus::{
    self, IBUS_IC_IFACE, IBUS_IC_PREFIX, IBUS_PORTAL_BUS_NAME, IBUS_PORTAL_IFACE, IBUS_PORTAL_PATH,
    IBUS_PURPOSE_PASSWORD, IBUS_PURPOSE_PIN, IBUS_RELEASE_MASK, IBUS_SUPER_MASK,
};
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
    (!addr.is_empty()).then_some(PrivateBusGuard { child, addr })
}

fn test_controller() -> DaemonController {
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    controller::new_controller(engine)
}

fn pump_shared_server(
    bus: &mut DBusBus,
    fcitx: &mut dbus_fcitx::FcitxPortalState,
    ibus: &mut dbus_ibus::IbusPortalState,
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
        let (h1, _) = unsafe { dbus_fcitx::handle_message(bus, fcitx, ctrl, msg) };
        if !h1 {
            let _ = unsafe { dbus_ibus::handle_message(bus, ibus, ctrl, msg) };
        }
        unsafe { dbus_ffi::unref_message(msg) };
    }
}

#[test]
fn ibus_content_type_and_state_bitmask_decoding() {
    assert_eq!(
        dbus_ibus::ibus_content_type_to_purpose(0, 0),
        InputPurpose::Normal
    );
    assert_eq!(
        dbus_ibus::ibus_content_type_to_purpose(IBUS_PURPOSE_PASSWORD, 0),
        InputPurpose::Password
    );
    assert_eq!(
        dbus_ibus::ibus_content_type_to_purpose(IBUS_PURPOSE_PIN, 0),
        InputPurpose::Pin
    );

    assert_eq!(dbus_ibus::ibus_state_to_mods_and_release(0), (0, false));
    assert_eq!(
        dbus_ibus::ibus_state_to_mods_and_release(1 | (1 << 2) | (1 << 3) | IBUS_SUPER_MASK),
        (MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_SUPER, false)
    );
    assert_eq!(
        dbus_ibus::ibus_state_to_mods_and_release((1 << 2) | IBUS_RELEASE_MASK),
        (MOD_CTRL, true)
    );
}

#[test]
fn private_dbus_ibus_portal_e2e_ibustext_variant_password_and_cleanup() {
    let Some(_guard) = spawn_private_dbus() else {
        return;
    };
    let Some(api) = dbus_api() else {
        return;
    };
    let mut srv = dbus_ffi::connect_address(&_guard.addr).expect("server connect");
    let mut fcitx = dbus_fcitx::new_fcitx_portal();
    let mut ibus = dbus_ibus::new_ibus_portal();
    dbus_fcitx::register_fcitx_portal(&mut srv, &mut fcitx).expect("register fcitx");
    dbus_ibus::register_ibus_portal(&mut srv, &mut ibus).expect("register ibus");
    let mut ctrl = test_controller();

    let addr = _guard.addr.clone();
    let client_handle = std::thread::spawn(move || -> (String, String, String, String) {
        let mut cli = dbus_ffi::connect_address(&addr).expect("client connect");
        dbus_ffi::enable_server_inbox(&mut cli);
        let call = |path: &str, iface: &str, member: &str| -> *mut DBusMessage {
            let (cp, ci, cm) = (
                CString::new(path).unwrap(),
                CString::new(iface).unwrap(),
                CString::new(member).unwrap(),
            );
            unsafe {
                (api.message_new_method_call)(
                    CString::new(IBUS_PORTAL_BUS_NAME).unwrap().as_ptr(),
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

        // 1) CreateInputContext("glfw-app") -> "/org/freedesktop/IBus/InputContext_1"
        let req = call(IBUS_PORTAL_PATH, IBUS_PORTAL_IFACE, "CreateInputContext");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(req, &mut it);
            dbus_msg::append_string(api, &mut it, "glfw-app");
        }
        let rep = rpc(&cli, req);
        let mut it = unsafe { dbus_msg::iter_init(api, rep) }.unwrap();
        let ic_path = unsafe { dbus_msg::iter_read_string(api, &mut it) }.unwrap();
        unsafe { dbus_ffi::unref_message(rep) };

        // 2) FocusIn + SetCursorLocation(320, 240, 2, 18)
        unsafe { dbus_ffi::unref_message(rpc(&cli, call(&ic_path, IBUS_IC_IFACE, "FocusIn"))) };
        let loc_req = call(&ic_path, IBUS_IC_IFACE, "SetCursorLocation");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(loc_req, &mut it);
            for v in [320i32, 240, 2, 18] {
                dbus_msg::append_i32(api, &mut it, v);
            }
        }
        unsafe { dbus_ffi::unref_message(rpc(&cli, loc_req)) };

        // 3) ProcessKeyEvent("nihao ") press + IBUS_RELEASE_MASK release -> CommitText(IBusText)
        for (idx, sym) in (*b"nihao ").into_iter().enumerate() {
            for state in [0u32, IBUS_RELEASE_MASK] {
                let kreq = call(&ic_path, IBUS_IC_IFACE, "ProcessKeyEvent");
                unsafe {
                    let mut it = dbus_msg::new_iter();
                    (api.message_iter_init_append)(kreq, &mut it);
                    dbus_msg::append_u32(api, &mut it, u32::from(sym));
                    dbus_msg::append_u32(api, &mut it, 10 + idx as u32);
                    dbus_msg::append_u32(api, &mut it, state);
                }
                let krep = rpc(&cli, kreq);
                let mut kit = unsafe { dbus_msg::iter_init(api, krep) }.unwrap();
                assert_eq!(
                    unsafe { dbus_msg::iter_read_bool(api, &mut kit) },
                    Some(true)
                );
                unsafe { dbus_ffi::unref_message(krep) };
            }
        }

        // Decode CommitText(v<(sa{sv}sv)>) signal thoroughly!
        dbus_ffi::dispatch_pending(&cli);
        let (mut tag, mut text, mut attr_tag) = (String::new(), String::new(), String::new());
        for m in dbus_ffi::drain_inbox(&mut cli) {
            unsafe {
                if dbus_msg::msg_member(api, m).as_deref() == Some("CommitText") {
                    if let Some(mut it) = dbus_msg::iter_init(api, m) {
                        assert_eq!((api.message_iter_get_arg_type)(&mut it), DBUS_TYPE_VARIANT);
                        let mut var = dbus_msg::new_iter();
                        (api.message_iter_recurse)(&mut it, &mut var);
                        assert_eq!((api.message_iter_get_arg_type)(&mut var), DBUS_TYPE_STRUCT);
                        let mut st = dbus_msg::new_iter();
                        (api.message_iter_recurse)(&mut var, &mut st);
                        tag = dbus_msg::iter_read_string(api, &mut st).unwrap_or_default();
                        let _ = (api.message_iter_next)(&mut st); // skip a{sv}
                        text = dbus_msg::iter_read_string(api, &mut st).unwrap_or_default();
                        let mut avar = dbus_msg::new_iter();
                        (api.message_iter_recurse)(&mut st, &mut avar);
                        let mut ast = dbus_msg::new_iter();
                        (api.message_iter_recurse)(&mut avar, &mut ast);
                        attr_tag = dbus_msg::iter_read_string(api, &mut ast).unwrap_or_default();
                    }
                }
                dbus_ffi::unref_message(m);
            }
        }

        // 4) SetContentType(Password=8) bypasses IME completely.
        let ct_req = call(&ic_path, IBUS_IC_IFACE, "SetContentType");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(ct_req, &mut it);
            dbus_msg::append_u32(api, &mut it, IBUS_PURPOSE_PASSWORD);
            dbus_msg::append_u32(api, &mut it, 0);
        }
        unsafe { dbus_ffi::unref_message(rpc(&cli, ct_req)) };
        let pw_req = call(&ic_path, IBUS_IC_IFACE, "ProcessKeyEvent");
        unsafe {
            let mut it = dbus_msg::new_iter();
            (api.message_iter_init_append)(pw_req, &mut it);
            dbus_msg::append_u32(api, &mut it, u32::from(b'a'));
            dbus_msg::append_u32(api, &mut it, 30);
            dbus_msg::append_u32(api, &mut it, 0);
        }
        let pw_rep = rpc(&cli, pw_req);
        let mut pit = unsafe { dbus_msg::iter_init(api, pw_rep) }.unwrap();
        assert_eq!(
            unsafe { dbus_msg::iter_read_bool(api, &mut pit) },
            Some(false)
        );
        unsafe { dbus_ffi::unref_message(pw_rep) };

        (ic_path, tag, text, attr_tag)
    });

    let deadline = Instant::now() + Duration::from_secs(4);
    while !client_handle.is_finished() && Instant::now() < deadline {
        pump_shared_server(&mut srv, &mut fcitx, &mut ibus, &mut ctrl, 10);
    }
    let (ic_path, tag, text, attr_tag) = client_handle.join().expect("client thread ok");
    assert!(ic_path.starts_with(IBUS_IC_PREFIX));
    assert_eq!(tag, "IBusText");
    assert_eq!(text, "你好");
    assert_eq!(attr_tag, "IBusAttrList");

    let reclaim_deadline = Instant::now() + Duration::from_secs(2);
    while !ctrl.ics.is_empty() && Instant::now() < reclaim_deadline {
        pump_shared_server(&mut srv, &mut fcitx, &mut ibus, &mut ctrl, 10);
    }
    assert!(ctrl.ics.is_empty(), "NameOwnerChanged must reclaim IBus IC");
    assert!(ibus.by_path.is_empty());
}
