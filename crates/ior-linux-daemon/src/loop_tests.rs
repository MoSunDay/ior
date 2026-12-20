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
