//! Pure-Rust non-blocking Linux event loop (`epoll` + `timerfd` + `signalfd`).
//!
//! Zero crates.io external dependencies; every kernel fd is created with
//! `CLOEXEC` + `NONBLOCK` so child processes (`pw-record`, `ior-settings`)
//! never inherit daemon descriptors.

use std::collections::HashMap;
use std::ffi::{c_int, c_long, c_void};
use std::io;
use std::os::fd::RawFd;
use std::ptr;

use crate::sys_ffi::{
    close, epoll_create1, epoll_ctl, epoll_wait, pipe2, read, sigaddset, sigemptyset, signalfd,
    sigprocmask, timerfd_create, timerfd_settime, write, EpollEvent, Itimerspec, SigSet,
    SignalfdSiginfo, Timespec, CLOCK_MONOTONIC, EAGAIN, EINTR, EPOLL_CLOEXEC, EPOLL_CTL_ADD,
    EPOLL_CTL_DEL, EPOLL_CTL_MOD, O_CLOEXEC, O_NONBLOCK, SFD_CLOEXEC, SFD_NONBLOCK, SIGHUP, SIGINT,
    SIGTERM, SIG_BLOCK, TFD_CLOEXEC, TFD_NONBLOCK,
};
pub use crate::sys_ffi::{EPOLL_ERR, EPOLL_HUP, EPOLL_IN, EPOLL_OUT};

/// Caller-defined identifier returned by [`wait`] when a fd or timer fires.
pub type LoopToken = u64;

/// High-level daemon lifecycle signals delivered via `signalfd`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonSignal {
    Terminate,
    Reload,
}

/// One ready event produced by [`wait`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadyEvent {
    pub token: LoopToken,
    pub events: u32,
}

/// Owned single-threaded Linux `epoll` loop with timer & signal sources.
pub struct SysLoop {
    epoll_fd: RawFd,
    timers: HashMap<LoopToken, RawFd>,
    signal_fd: Option<RawFd>,
    wake_fds: Option<(RawFd, RawFd)>,
}

impl Drop for SysLoop {
    fn drop(&mut self) {
        close_loop(self);
    }
}

/// Creates a new `epoll` event loop (`EPOLL_CLOEXEC`).
pub fn new_loop() -> io::Result<SysLoop> {
    let epfd = unsafe { epoll_create1(EPOLL_CLOEXEC) };
    if epfd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(SysLoop {
        epoll_fd: epfd,
        timers: HashMap::new(),
        signal_fd: None,
        wake_fds: None,
    })
}

/// Returns the underlying `epoll` fd (for diagnostics/tests).
pub fn epoll_fd(lp: &SysLoop) -> RawFd {
    lp.epoll_fd
}

/// Registers an external non-blocking `fd` with `events` mapped to `token`.
pub fn add_fd(lp: &mut SysLoop, fd: RawFd, events: u32, token: LoopToken) -> io::Result<()> {
    ctl_fd(lp.epoll_fd, EPOLL_CTL_ADD, fd, events, token)
}

/// Updates the interest mask or token of an already registered `fd`.
pub fn mod_fd(lp: &mut SysLoop, fd: RawFd, events: u32, token: LoopToken) -> io::Result<()> {
    ctl_fd(lp.epoll_fd, EPOLL_CTL_MOD, fd, events, token)
}

/// Unregisters `fd` from the `epoll` instance without closing `fd`.
pub fn del_fd(lp: &mut SysLoop, fd: RawFd) -> io::Result<()> {
    let rc = unsafe { epoll_ctl(lp.epoll_fd, EPOLL_CTL_DEL, fd, ptr::null_mut()) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Arms a one-shot monotonic timer (never spins on slow frames).
pub fn arm_oneshot_timer(lp: &mut SysLoop, token: LoopToken, delay_ms: u64) -> io::Result<()> {
    let tfd = ensure_timer_fd(lp, token)?;
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: ms_to_timespec(delay_ms.max(1)),
    };
    set_timer_spec(tfd, &spec)
}

/// Arms a periodic monotonic timer firing every `interval_ms` milliseconds.
pub fn arm_periodic_timer(lp: &mut SysLoop, token: LoopToken, interval_ms: u64) -> io::Result<()> {
    let tfd = ensure_timer_fd(lp, token)?;
    let ts = ms_to_timespec(interval_ms.max(1));
    set_timer_spec(
        tfd,
        &Itimerspec {
            it_interval: ts,
            it_value: ts,
        },
    )
}

/// Disarms an existing logical timer cleanly (no-op if never armed).
pub fn disarm_timer(lp: &mut SysLoop, token: LoopToken) -> io::Result<()> {
    let Some(&tfd) = lp.timers.get(&token) else {
        return Ok(());
    };
    let zero = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    set_timer_spec(
        tfd,
        &Itimerspec {
            it_interval: zero,
            it_value: zero,
        },
    )
}

/// Drains pending expiration count from `timerfd` (`0` if `EAGAIN`).
pub fn drain_timer(lp: &SysLoop, token: LoopToken) -> u64 {
    let Some(&tfd) = lp.timers.get(&token) else {
        return 0;
    };
    let mut expirations: u64 = 0;
    let n = unsafe {
        read(
            tfd,
            (&mut expirations as *mut u64).cast::<c_void>(),
            std::mem::size_of::<u64>(),
        )
    };
    if n == std::mem::size_of::<u64>() as isize {
        expirations
    } else {
        0
    }
}

/// Installs non-blocking `signalfd` for `SIGINT`, `SIGTERM`, and `SIGHUP`.
pub fn install_signals(lp: &mut SysLoop, token: LoopToken) -> io::Result<()> {
    if lp.signal_fd.is_some() {
        return Ok(());
    }
    let mut mask = SigSet { val: [0u64; 16] };
    unsafe {
        sigemptyset(&mut mask);
        sigaddset(&mut mask, SIGINT);
        sigaddset(&mut mask, SIGTERM);
        sigaddset(&mut mask, SIGHUP);
        if sigprocmask(SIG_BLOCK, &mask, ptr::null_mut()) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let sfd = unsafe { signalfd(-1, &mask, SFD_CLOEXEC | SFD_NONBLOCK) };
    if sfd < 0 {
        return Err(io::Error::last_os_error());
    }
    if let Err(e) = add_fd(lp, sfd, EPOLL_IN, token) {
        unsafe { close(sfd) };
        return Err(e);
    }
    lp.signal_fd = Some(sfd);
    Ok(())
}

/// Reads one pending daemon signal without blocking (`None` when drained).
pub fn read_signal(lp: &SysLoop) -> Option<DaemonSignal> {
    let sfd = lp.signal_fd?;
    let mut info = SignalfdSiginfo {
        ssi_signo: 0,
        _pad: [0u8; 124],
    };
    let n = unsafe {
        read(
            sfd,
            (&mut info as *mut SignalfdSiginfo).cast::<c_void>(),
            std::mem::size_of::<SignalfdSiginfo>(),
        )
    };
    if n == std::mem::size_of::<SignalfdSiginfo>() as isize {
        signal_from_signo(info.ssi_signo as c_int)
    } else {
        None
    }
}

/// Maps raw POSIX signal number to [`DaemonSignal`].
pub fn signal_from_signo(signo: c_int) -> Option<DaemonSignal> {
    match signo {
        SIGINT | SIGTERM => Some(DaemonSignal::Terminate),
        SIGHUP => Some(DaemonSignal::Reload),
        _ => None,
    }
}

/// Installs an internal self-pipe wake source and returns the write-end fd.
pub fn install_wake_pipe(lp: &mut SysLoop, token: LoopToken) -> io::Result<RawFd> {
    if let Some((_, wfd)) = lp.wake_fds {
        return Ok(wfd);
    }
    let mut fds = [-1 as c_int; 2];
    if unsafe { pipe2(fds.as_mut_ptr(), O_CLOEXEC | O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    if let Err(e) = add_fd(lp, fds[0], EPOLL_IN, token) {
        unsafe {
            close(fds[0]);
            close(fds[1]);
        }
        return Err(e);
    }
    lp.wake_fds = Some((fds[0], fds[1]));
    Ok(fds[1])
}

/// Writes a 1-byte wake ping to `wake_write_fd` (non-blocking, best-effort).
pub fn ping_wake_fd(wake_write_fd: RawFd) {
    let b: u8 = 1;
    let _ = unsafe { write(wake_write_fd, (&b as *const u8).cast::<c_void>(), 1) };
}

/// Drains all buffered bytes from the wake pipe read end.
pub fn drain_wake_pipe(lp: &SysLoop) {
    let Some((rfd, _)) = lp.wake_fds else {
        return;
    };
    let mut buf = [0u8; 64];
    loop {
        let n = unsafe { read(rfd, buf.as_mut_ptr().cast::<c_void>(), buf.len()) };
        if n <= 0 {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if n == 0 || err == EAGAIN || err != EINTR {
                break;
            }
        }
    }
}

/// Waits up to `timeout_ms` (`-1` = infinite) and appends ready events to `out`.
pub fn wait(lp: &SysLoop, timeout_ms: i32, out: &mut Vec<ReadyEvent>) -> io::Result<usize> {
    out.clear();
    let mut raw = [EpollEvent { events: 0, data: 0 }; 64];
    loop {
        let n = unsafe {
            epoll_wait(
                lp.epoll_fd,
                raw.as_mut_ptr(),
                raw.len() as c_int,
                timeout_ms,
            )
        };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(EINTR) {
                continue;
            }
            return Err(err);
        }
        let count = n as usize;
        for ev in &raw[..count] {
            let events = ev.events;
            let token = ev.data;
            out.push(ReadyEvent { token, events });
        }
        return Ok(count);
    }
}

/// Closes all owned kernel descriptors cleanly (idempotent).
pub fn close_loop(lp: &mut SysLoop) {
    for (_, tfd) in lp.timers.drain() {
        unsafe { close(tfd) };
    }
    if let Some(sfd) = lp.signal_fd.take() {
        unsafe { close(sfd) };
    }
    if let Some((rfd, wfd)) = lp.wake_fds.take() {
        unsafe {
            close(rfd);
            close(wfd);
        }
    }
    if lp.epoll_fd >= 0 {
        unsafe { close(lp.epoll_fd) };
        lp.epoll_fd = -1;
    }
}

fn ctl_fd(epfd: RawFd, op: c_int, fd: RawFd, events: u32, token: LoopToken) -> io::Result<()> {
    let mut ev = EpollEvent {
        events,
        data: token,
    };
    let rc = unsafe { epoll_ctl(epfd, op, fd, &mut ev) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn ensure_timer_fd(lp: &mut SysLoop, token: LoopToken) -> io::Result<RawFd> {
    if let Some(&tfd) = lp.timers.get(&token) {
        return Ok(tfd);
    }
    let tfd = unsafe { timerfd_create(CLOCK_MONOTONIC, TFD_CLOEXEC | TFD_NONBLOCK) };
    if tfd < 0 {
        return Err(io::Error::last_os_error());
    }
    if let Err(e) = add_fd(lp, tfd, EPOLL_IN, token) {
        unsafe { close(tfd) };
        return Err(e);
    }
    lp.timers.insert(token, tfd);
    Ok(tfd)
}

fn set_timer_spec(tfd: RawFd, spec: &Itimerspec) -> io::Result<()> {
    let rc = unsafe { timerfd_settime(tfd, 0, spec, ptr::null_mut()) };
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn ms_to_timespec(ms: u64) -> Timespec {
    Timespec {
        tv_sec: (ms / 1_000) as c_long,
        tv_nsec: ((ms % 1_000) * 1_000_000) as c_long,
    }
}
