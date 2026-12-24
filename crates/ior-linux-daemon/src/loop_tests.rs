//! Unit & integration tests for `sys_loop` (`epoll`/`timerfd`/`signalfd`) and `instance_lock`.

use std::ffi::{c_int, c_void};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::instance_lock;
use crate::sys_loop::{self, DaemonSignal, ReadyEvent, EPOLL_HUP, EPOLL_IN};

const O_CLOEXEC: c_int = 0x80000;
const O_NONBLOCK: c_int = 0x800;

extern "C" {
    fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
}

fn temp_lock_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("ior-daemon-test-{}-{tag}.lock", std::process::id()))
}

#[test]
fn epoll_fd_delivers_readable_and_hup_and_supports_del() {
    let mut lp = sys_loop::new_loop().expect("epoll_create1");
    let mut fds = [-1 as c_int; 2];
    assert_eq!(
        unsafe { pipe2(fds.as_mut_ptr(), O_CLOEXEC | O_NONBLOCK) },
        0
    );
    let (rfd, wfd) = (fds[0], fds[1]);

    sys_loop::add_fd(&mut lp, rfd, EPOLL_IN, 42).expect("add_fd");
    let mut ready: Vec<ReadyEvent> = Vec::new();
    assert_eq!(sys_loop::wait(&lp, 5, &mut ready).unwrap(), 0);

    let payload = [0x5Au8];
    assert_eq!(
        unsafe { write(wfd, payload.as_ptr().cast::<c_void>(), 1) },
        1
    );
    let n = sys_loop::wait(&lp, 100, &mut ready).unwrap();
    assert_eq!(n, 1);
    assert_eq!(ready[0].token, 42);
    assert_ne!(ready[0].events & EPOLL_IN, 0);

    // Drain the 1-byte payload so epoll genuinely waits for EPOLL_HUP after close(wfd)
    // (avoiding a false-early EPOLL_IN return if a sibling test thread is mid-fork/exec).
    let mut rx = [0u8; 1];
    assert_eq!(unsafe { read(rfd, rx.as_mut_ptr().cast::<c_void>(), 1) }, 1);
    assert_eq!(rx[0], 0x5A);

    // Closing write end produces EPOLL_HUP.
    unsafe { close(wfd) };
    let n2 = sys_loop::wait(&lp, 500, &mut ready).unwrap();
    assert_eq!(n2, 1);
    assert_ne!(ready[0].events & EPOLL_HUP, 0);

    sys_loop::del_fd(&mut lp, rfd).expect("del_fd");
    assert_eq!(sys_loop::wait(&lp, 5, &mut ready).unwrap(), 0);
    unsafe { close(rfd) };
}

#[test]
fn oneshot_timer_fires_once_without_spinning_and_supports_disarm() {
    let mut lp = sys_loop::new_loop().expect("epoll_create1");
    let mut ready = Vec::new();

    sys_loop::arm_oneshot_timer(&mut lp, 100, 25).expect("arm_oneshot_timer");
    let t0 = Instant::now();
    let n = sys_loop::wait(&lp, 300, &mut ready).unwrap();
    assert_eq!(n, 1);
    assert_eq!(ready[0].token, 100);
    assert!(t0.elapsed() >= Duration::from_millis(15));
    assert!(sys_loop::drain_timer(&lp, 100) >= 1);

    // One-shot timer must NOT spin after drain.
    assert_eq!(sys_loop::wait(&lp, 40, &mut ready).unwrap(), 0);

    // Disarming before expiry prevents firing.
    sys_loop::arm_oneshot_timer(&mut lp, 101, 40).expect("arm 101");
    sys_loop::disarm_timer(&mut lp, 101).expect("disarm 101");
    assert_eq!(sys_loop::wait(&lp, 60, &mut ready).unwrap(), 0);
}

#[test]
fn periodic_timer_fires_repeatedly_and_wake_pipe_interrupts_wait() {
    let mut lp = sys_loop::new_loop().expect("epoll_create1");
    let mut ready = Vec::new();

    sys_loop::arm_periodic_timer(&mut lp, 200, 20).expect("arm_periodic_timer");
    let mut ticks = 0u64;
    for _ in 0..3 {
        let n = sys_loop::wait(&lp, 200, &mut ready).unwrap();
        assert!(n >= 1);
        assert_eq!(ready[0].token, 200);
        ticks += sys_loop::drain_timer(&lp, 200);
    }
    assert!(ticks >= 3);
    sys_loop::disarm_timer(&mut lp, 200).expect("disarm periodic");

    let wfd = sys_loop::install_wake_pipe(&mut lp, 300).expect("wake pipe");
    sys_loop::ping_wake_fd(wfd);
    let n = sys_loop::wait(&lp, 100, &mut ready).unwrap();
    assert_eq!(n, 1);
    assert_eq!(ready[0].token, 300);
    sys_loop::drain_wake_pipe(&lp);
    assert_eq!(sys_loop::wait(&lp, 10, &mut ready).unwrap(), 0);
}

#[test]
fn signal_mapping_covers_terminate_and_reload() {
    assert_eq!(
        sys_loop::signal_from_signo(2),
        Some(DaemonSignal::Terminate)
    );
    assert_eq!(
        sys_loop::signal_from_signo(15),
        Some(DaemonSignal::Terminate)
    );
    assert_eq!(sys_loop::signal_from_signo(1), Some(DaemonSignal::Reload));
    assert_eq!(sys_loop::signal_from_signo(99), None);
}

#[test]
fn instance_lock_rejects_second_holder_and_releases_cleanly() {
    let path = temp_lock_path("exclusive");
    let _ = fs::remove_file(&path);

    let lock = instance_lock::acquire_lock(&path, false, 500).expect("first lock");
    assert_eq!(
        instance_lock::read_lock_pid(&path),
        Some(std::process::id())
    );
    assert_eq!(instance_lock::lock_path(&lock), path.as_path());

    // Second acquire without --replace must fail cleanly with holder PID.
    let err = instance_lock::acquire_lock(&path, false, 100)
        .err()
        .expect("second acquire should fail");
    assert!(err.contains("already running"), "unexpected err: {err}");

    instance_lock::release_lock(lock);
    assert!(!path.exists(), "lock file should be unlinked on release");

    // Re-acquiring succeeds immediately after release.
    let lock2 = instance_lock::acquire_lock(&path, false, 500).expect("reacquire");
    instance_lock::release_lock(lock2);
}

#[test]
fn instance_lock_replace_terminates_previous_holder_and_takes_over() {
    let path = temp_lock_path("replace");
    let _ = fs::remove_file(&path);

    // Spawn an independent child process that holds flock and writes its PID.
    let script = r#"
import fcntl, os, signal, sys, time
path = sys.argv[1]
f = open(path, "a+")
fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
f.seek(0); f.truncate()
f.write(f"{os.getpid()}\n"); f.flush()
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
print("READY", flush=True)
time.sleep(30)
"#;
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&path)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn python3 flock holder");

    // Wait for child to emit READY so flock + PID are definitely established.
    let mut out = child.stdout.take().expect("stdout");
    let mut line = [0u8; 6];
    std::io::Read::read_exact(&mut out, &mut line).expect("read READY");
    assert_eq!(&line, b"READY\n");
    let old_pid = child.id();
    assert_eq!(instance_lock::read_lock_pid(&path), Some(old_pid));

    // `--replace` must send SIGTERM to old_pid and acquire the lock cleanly.
    let lock = instance_lock::acquire_lock(&path, true, 2_000).expect("replace lock");
    assert_eq!(
        instance_lock::read_lock_pid(&path),
        Some(std::process::id())
    );

    let status = child.wait().expect("wait child");
    assert!(status.success(), "child should exit cleanly on SIGTERM");
    instance_lock::release_lock(lock);
}

#[test]
fn instance_lock_replace_survives_unlink_on_exit_without_split_brain() {
    let path = temp_lock_path("replace-unlink");
    let _ = fs::remove_file(&path);

    // Child mimics an older daemon that unlinks its lock path on SIGTERM before exit.
    let script = r#"
import fcntl, os, signal, sys, time
path = sys.argv[1]
f = open(path, "a+")
fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
f.seek(0); f.truncate()
f.write(f"{os.getpid()}\n"); f.flush()
def on_term(*_):
    try:
        os.unlink(path)
    except OSError:
        pass
    sys.exit(0)
signal.signal(signal.SIGTERM, on_term)
print("READY", flush=True)
time.sleep(30)
"#;
    let mut child = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(&path)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn child");

    let mut out = child.stdout.take().expect("stdout");
    let mut line = [0u8; 6];
    std::io::Read::read_exact(&mut out, &mut line).expect("read READY");
    assert_eq!(&line, b"READY\n");

    let lock = instance_lock::acquire_lock(&path, true, 2_000).expect("replace lock");
    let _ = child.wait();
    assert!(path.exists(), "replacement must lock a live path on disk");
    assert_eq!(
        instance_lock::read_lock_pid(&path),
        Some(std::process::id())
    );
    // A third concurrent instance MUST be rejected (no split-brain).
    assert!(
        instance_lock::acquire_lock(&path, false, 100).is_err(),
        "live replacement lock must reject a third instance"
    );
    instance_lock::release_lock(lock);
}

#[test]
fn dirty_flags_and_idle_trim_timer_reclaim_once_idempotently() {
    use std::collections::{HashMap, VecDeque};
    use std::ptr;

    use engine_core::config::EngineConfig;
    use engine_core::dict::Dictionary;
    use ior_engine::{cui_bridge, engine_state};

    use crate::controller;
    use crate::controller_types::{ControllerEffect, FrontendKind};
    use crate::cui_presenter;
    use crate::daemon_effects::{self, DaemonRuntime, TOK_TIMER_IDLE_TRIM};
    use crate::daemon_x11_retry;
    use crate::dbus_fcitx;
    use crate::dbus_ffi::DBusBus;
    use crate::dbus_ibus;
    use crate::tray_sni;
    use crate::wl_session::{self, WlImMode};

    // 1) WlSession::metrics_dirty transitions cleanly without redundant syncs.
    let mut sess = wl_session::new_mock_session(WlImMode::V1);
    assert!(wl_session::sync_metrics_if_dirty(&mut sess));
    assert!(!wl_session::sync_metrics_if_dirty(&mut sess));
    sess.metrics_dirty = true;
    assert!(wl_session::sync_metrics_if_dirty(&mut sess));
    assert!(!wl_session::sync_metrics_if_dirty(&mut sess));

    // 2) DBusBus watches_dirty / timeouts_dirty clear once synced and skip redundant work.
    let dict = Dictionary::from_tsv("ni'hao\t你好\t1000\n").expect("dict");
    let engine = engine_state::new_engine_with(EngineConfig::default(), dict);
    let mut ctrl = controller::new_controller(engine);
    let ic = controller::register_ic(&mut ctrl, FrontendKind::WaylandV1, false, "foot");
    let _ = controller::focus_in(&mut ctrl, ic);
    for (idx, ch) in "nihao".bytes().enumerate() {
        let _ = controller::handle_key(
            &mut ctrl,
            ic,
            u32::from(ch),
            0,
            10 + idx as u32,
            false,
            false,
        );
    }

    let mock_bus = Box::new(DBusBus {
        conn: ptr::null_mut(),
        watches: Vec::new(),
        timeouts: Vec::new(),
        watches_dirty: true,
        timeouts_dirty: true,
        inbox: VecDeque::new(),
        inbox_enabled: false,
        name_owner_watch_installed: false,
    });
    let mut rt = DaemonRuntime {
        ev_loop: sys_loop::new_loop().expect("epoll"),
        ctrl,
        wl: Some(sess),
        wl_cui_attached: false,
        cui: cui_presenter::new_presenter(),
        dbus: Some(mock_bus),
        dbus_fds: HashMap::new(),
        fcitx: dbus_fcitx::new_fcitx_portal(),
        ibus: dbus_ibus::new_ibus_portal(),
        tray: tray_sni::new_tray_sni(),
        xim: None,
        x11_attach: daemon_x11_retry::new_x11_attach_state(false, "ior".to_string()),
        idle_trim_armed: false,
    };

    daemon_effects::sync_dbus_watches(&mut rt);
    daemon_effects::sync_dbus_timeouts(&mut rt);
    let bus = rt.dbus.as_ref().expect("bus");
    assert!(!bus.watches_dirty && !bus.timeouts_dirty);

    // 3) Render active candidate canvas, then verify HideCui arms idle trim & PresentCui disarms it.
    let d0 = cui_bridge::render_frame_canvas(&mut rt.ctrl.engine, 2.0, true, 1_000);
    assert!(d0.width_px >= 200 && rt.ctrl.engine.cui.canvas.pixels.len() > 10_000);

    rt.ctrl.panel_owner_ic = None;
    daemon_effects::dispatch_effects(&mut rt, vec![ControllerEffect::HideCui]);
    assert!(rt.idle_trim_armed, "HideCui must arm one-shot idle trim");

    daemon_effects::dispatch_effects(&mut rt, vec![ControllerEffect::PresentCui { ic }]);
    assert!(
        !rt.idle_trim_armed,
        "PresentCui must disarm pending idle trim immediately"
    );

    // 4) Short 25ms one-shot trim fires once, trims CUI+dict+allocator, stays 0 Hz afterwards,
    //    is idempotent, and rebuilds cleanly on next typing burst.
    let d1 = cui_bridge::render_frame_canvas(&mut rt.ctrl.engine, 2.0, true, 1_050);
    assert!(d1.width_px >= 200 && rt.ctrl.engine.cui.canvas.pixels.len() > 10_000);
    rt.cui.visible = false;
    rt.ctrl.panel_owner_ic = None;
    daemon_effects::arm_idle_trim_with_delay(&mut rt, 25);
    assert!(rt.idle_trim_armed);

    let mut ready = Vec::new();
    let n = sys_loop::wait(&rt.ev_loop, 300, &mut ready).expect("wait");
    assert_eq!(n, 1);
    assert_eq!(ready[0].token, TOK_TIMER_IDLE_TRIM);
    assert!(sys_loop::drain_timer(&rt.ev_loop, TOK_TIMER_IDLE_TRIM) >= 1);
    assert!(daemon_effects::run_idle_memory_trim(&mut rt));
    assert!(!rt.idle_trim_armed);
    assert_eq!(rt.ctrl.engine.cui.canvas.pixels.len(), 1);
    assert_eq!(rt.ctrl.engine.cui.bytes_buf.capacity(), 0);

    // Must remain strictly 0 Hz (no re-arming or periodic firing).
    assert_eq!(sys_loop::wait(&rt.ev_loop, 50, &mut ready).unwrap(), 0);
    // Idempotent second call + seamless recovery on next render & dict lookup.
    assert!(daemon_effects::run_idle_memory_trim(&mut rt));
    assert_eq!(
        rt.ctrl
            .engine
            .session
            .dict
            .lookup_top("ni'hao")
            .map(|(w, _)| w),
        Some("你好")
    );
    let d2 = cui_bridge::render_frame_canvas(&mut rt.ctrl.engine, 2.0, true, 2_000);
    assert!(d2.width_px >= 200 && rt.ctrl.engine.cui.canvas.pixels.len() > 10_000);
}
