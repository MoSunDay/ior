//! Tests for `ctl_ipc`, `daemon_effects` control-IPC dispatch, and non-intrusive `--doctor`.

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::controller;
use crate::ctl_ipc::{self, CtlCommand, StatusReport};
use crate::cui_presenter;
use crate::daemon_effects::{self, DaemonRuntime};
use crate::daemon_x11_retry;
use crate::dbus_fcitx;
use crate::dbus_ibus;
use crate::sys_loop;
use crate::tray_sni;

fn temp_sock_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    PathBuf::from(format!(
        "/tmp/ior-ctl-test-{tag}-{}-{nanos}.sock",
        std::process::id()
    ))
}

fn new_headless_runtime() -> DaemonRuntime {
    let engine = ior_engine::engine_state::new_engine();
    DaemonRuntime {
        ev_loop: sys_loop::new_loop().expect("sys_loop"),
        ctrl: controller::new_controller(engine),
        wl: None,
        wl_cui_attached: false,
        cui: cui_presenter::new_presenter(),
        dbus: None,
        dbus_fds: HashMap::new(),
        fcitx: dbus_fcitx::new_fcitx_portal(),
        ibus: dbus_ibus::new_ibus_portal(),
        tray: tray_sni::new_tray_sni(),
        xim: None,
        x11_attach: daemon_x11_retry::new_x11_attach_state(false, "ior".to_string()),
        idle_trim_armed: false,
    }
}

#[test]
fn ctl_parse_and_status_json_formatting() {
    assert_eq!(ctl_ipc::parse_ctl_command("status\n"), CtlCommand::Status);
    assert_eq!(ctl_ipc::parse_ctl_command(" reload "), CtlCommand::Reload);
    assert_eq!(ctl_ipc::parse_ctl_command("toggle"), CtlCommand::Toggle);
    assert_eq!(ctl_ipc::parse_ctl_command("doctor\r\n"), CtlCommand::Doctor);
    assert_eq!(
        ctl_ipc::parse_ctl_command("ping"),
        CtlCommand::Unknown("ping".to_string())
    );

    let json = ctl_ipc::format_status_json(&StatusReport {
        pid: 4242,
        wayland_mode: "wayland_v1",
        dbus_fcitx: true,
        dbus_ibus: true,
        xim_name: "fcitx".to_string(),
        has_cui_wl: true,
        has_cui_x11: true,
        has_tray: true,
        ascii_mode: false,
        full_width: false,
        voice_phase: 0,
        opencoder_phase: 0,
        ic_count: 2,
        focused_ic: Some(7),
    });
    assert!(json.contains("\"ok\":true"));
    assert!(json.contains("\"pid\":4242"));
    assert!(json.contains("\"wayland_mode\":\"wayland_v1\""));
    assert!(json.contains("\"dbus_fcitx\":true"));
    assert!(json.contains("\"dbus_ibus\":true"));
    assert!(json.contains("\"xim_name\":\"fcitx\""));
    assert!(json.contains("\"focused_ic\":7"));

    let err_json = ctl_ipc::format_error_json("bad \"cmd\"\\x");
    assert_eq!(
        err_json,
        "{\"ok\":false,\"error\":\"bad \\\"cmd\\\"\\\\x\"}"
    );
}

#[test]
fn ctl_socket_permissions_and_roundtrip_commands() {
    let sock = temp_sock_path("e2e");
    let srv = ctl_ipc::bind_ctl_server(&sock).expect("bind_ctl_server");
    let mode = fs::metadata(&sock).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "control socket must enforce 0600 permissions");

    let mut rt = new_headless_runtime();
    let initial_ascii = ior_engine::engine_state::ascii_mode(&rt.ctrl.engine);

    for (cmd, expected_substr) in [
        ("status", "\"wayland_mode\":\"none\""),
        ("reload", "\"action\":\"reload\""),
        ("toggle", "\"action\":\"toggle\""),
        ("doctor", "\"daemon_running\":true"),
        ("unknown_op", "\"ok\":false"),
    ] {
        let sock_c = sock.clone();
        let cmd_s = cmd.to_string();
        let client = thread::spawn(move || ctl_ipc::send_ctl_command(&sock_c, &cmd_s));
        let mut reply_ok = false;
        for _ in 0..300 {
            daemon_effects::handle_ctl_ready(&mut rt, &srv);
            if client.is_finished() {
                reply_ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(reply_ok, "client timed out for cmd={cmd}");
        let reply = client
            .join()
            .expect("client thread")
            .expect("send_ctl_command");
        assert!(
            reply.contains(expected_substr),
            "cmd={cmd} expected '{expected_substr}' in reply={reply}"
        );
    }

    let after_ascii = ior_engine::engine_state::ascii_mode(&rt.ctrl.engine);
    assert_ne!(initial_ascii, after_ascii, "toggle must flip ascii_mode");

    drop(srv);
    assert!(!sock.exists(), "Drop must remove Unix socket path");
}

#[test]
fn ctl_doctor_probe_is_non_intrusive_and_reports_host() {
    let unused_sock = temp_sock_path("doctor-absent");
    let rep = ctl_ipc::collect_doctor_report(&unused_sock);
    assert!(!rep.daemon_running);
    let text = ctl_ipc::format_doctor_text(&rep);
    assert!(text.contains("ior-daemon doctor"));
    assert!(text.contains("CONTROL_SOCKET:"));
    let json = ctl_ipc::format_doctor_json(&rep);
    assert!(json.contains("\"ok\":true"));
    eprintln!("[05-2 doctor probe]\n{text}");
}

#[test]
fn x11_retry_discovers_sorted_sockets_and_bounds_backoff() {
    let dir = std::env::temp_dir().join(format!("ior-x11-sock-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(dir.join("X2"), b"").expect("X2");
    fs::write(dir.join("X0"), b"").expect("X0");
    fs::write(dir.join("Xbad"), b"").expect("Xbad");
    fs::write(dir.join("other"), b"").expect("other");

    let list = daemon_x11_retry::discover_x11_displays_in(Some(":1"), &dir);
    assert_eq!(list, vec![":1", ":0", ":2"]);
    let list2 = daemon_x11_retry::discover_x11_displays_in(None, &dir);
    assert_eq!(list2, vec![":0", ":2"]);
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(daemon_x11_retry::next_retry_delay_ms(0), Some(500));
    assert_eq!(
        daemon_x11_retry::next_retry_delay_ms(daemon_x11_retry::X11_RETRY_DELAYS_MS.len()),
        None,
        "retry timer must stop permanently after bounded attempts"
    );
}

#[test]
fn ctl_ipc_does_not_hang_on_silent_client() {
    let sock = temp_sock_path("silent");
    let srv = ctl_ipc::bind_ctl_server(&sock).expect("bind");
    let _silent = std::os::unix::net::UnixStream::connect(&sock).expect("connect");
    let t0 = std::time::Instant::now();
    let cmds = ctl_ipc::accept_pending(&srv);
    assert!(cmds.is_empty());
    assert!(
        t0.elapsed() < Duration::from_millis(120),
        "silent client must not stall event loop"
    );
    drop(srv);
}
