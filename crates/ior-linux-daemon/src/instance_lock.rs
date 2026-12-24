//! Single-instance `flock` guard and graceful `--replace` takeover for `ior-daemon`.

use std::env;
use std::ffi::{c_int, c_uint};
use std::fs::{self, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;
const EWOULDBLOCK: i32 = 11;
const SIGTERM: c_int = 15;
const O_CLOEXEC: c_int = 0x80000;

/// Default maximum wait when replacing an older `ior-daemon` instance (3 s).
pub const DEFAULT_REPLACE_TIMEOUT_MS: u64 = 3_000;

extern "C" {
    fn flock(fd: c_int, operation: c_int) -> c_int;
    fn kill(pid: c_int, sig: c_int) -> c_int;
    fn getuid() -> c_uint;
    fn close(fd: c_int) -> c_int;
}

/// Exclusive lock handle kept alive for the lifetime of `ior-daemon`.
pub struct InstanceLock {
    fd: RawFd,
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        if self.fd >= 0 {
            // Only unlink if the path on disk still refers to the exact inode
            // we locked; prevents deleting a `--replace` successor's new file.
            if let Ok(meta) = fs::metadata(&self.path) {
                if meta.dev() == self.dev && meta.ino() == self.ino {
                    let _ = fs::remove_file(&self.path);
                }
            }
            unsafe { close(self.fd) };
            self.fd = -1;
        }
    }
}

/// Resolves the default per-user lock file path (`$XDG_RUNTIME_DIR/ior-daemon.lock`).
pub fn default_lock_path() -> PathBuf {
    if let Ok(dir) = env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("ior-daemon.lock");
        }
    }
    let uid = unsafe { getuid() };
    PathBuf::from(format!("/tmp/ior-daemon-{uid}.lock"))
}

/// Reads the PID recorded in `path`, if present and valid (`> 1`).
pub fn read_lock_pid(path: &Path) -> Option<u32> {
    let text = fs::read_to_string(path).ok()?;
    let pid = text.trim().parse::<u32>().ok()?;
    (pid > 1).then_some(pid)
}

/// Acquires an exclusive non-blocking `flock` on `path`.
///
/// When `replace` is true and another instance holds the lock, sends `SIGTERM`
/// to the recorded PID and polls until the lock is released or `timeout_ms`
/// elapses.
pub fn acquire_lock(path: &Path, replace: bool, timeout_ms: u64) -> Result<InstanceLock, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create lock directory {}: {e}", parent.display()))?;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50));
    loop {
        let mut file = open_lock_file(path)?;
        let fd = file.as_raw_fd();
        if !try_flock(fd)? {
            if !replace {
                let holder = read_lock_pid(path)
                    .map(|p| format!(" (pid {p})"))
                    .unwrap_or_default();
                return Err(format!(
                    "another ior-daemon instance is already running{holder}"
                ));
            }
            signal_existing_holder(path);
            wait_for_lock_until(fd, path, deadline, timeout_ms)?;
        }

        // Verify the locked fd still corresponds to the live inode at `path`
        // (protects against the classic flock+unlink race during `--replace`).
        let fd_meta = file
            .metadata()
            .map_err(|e| format!("failed to fstat lock fd: {e}"))?;
        let path_matches = fs::metadata(path)
            .is_ok_and(|pm| pm.dev() == fd_meta.dev() && pm.ino() == fd_meta.ino());
        if !path_matches {
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out waiting {timeout_ms}ms for stable lock inode at {}",
                    path.display()
                ));
            }
            drop(file);
            continue;
        }

        file.set_len(0)
            .and_then(|()| file.seek(SeekFrom::Start(0)))
            .and_then(|_| writeln!(file, "{}", std::process::id()))
            .and_then(|()| file.sync_data())
            .map_err(|e| format!("failed to write PID to {}: {e}", path.display()))?;

        return Ok(InstanceLock {
            fd: file.into_raw_fd(),
            path: path.to_path_buf(),
            dev: fd_meta.dev(),
            ino: fd_meta.ino(),
        });
    }
}

fn open_lock_file(path: &Path) -> Result<fs::File, String> {
    OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(O_CLOEXEC)
        .open(path)
        .map_err(|e| format!("failed to open lock file {}: {e}", path.display()))
}

/// Explicitly releases `lock` (equivalent to dropping it).
pub fn release_lock(lock: InstanceLock) {
    drop(lock);
}

/// Returns the filesystem path owned by `lock`.
pub fn lock_path(lock: &InstanceLock) -> &Path {
    &lock.path
}

fn try_flock(fd: RawFd) -> Result<bool, String> {
    let rc = unsafe { flock(fd, LOCK_EX | LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(EWOULDBLOCK) {
        return Ok(false);
    }
    Err(format!("flock failed: {err}"))
}

fn signal_existing_holder(path: &Path) {
    let self_pid = std::process::id();
    if let Some(old_pid) = read_lock_pid(path) {
        if old_pid != self_pid && old_pid <= i32::MAX as u32 {
            let _ = unsafe { kill(old_pid as c_int, SIGTERM) };
        }
    }
}

fn wait_for_lock_until(
    fd: RawFd,
    path: &Path,
    deadline: Instant,
    timeout_ms: u64,
) -> Result<(), String> {
    let mut signaled = false;
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
        if try_flock(fd)? {
            return Ok(());
        }
        if !signaled {
            signal_existing_holder(path);
            signaled = true;
        }
    }
    let holder = read_lock_pid(path)
        .map(|p| format!(" (pid {p})"))
        .unwrap_or_default();
    Err(format!(
        "timed out waiting {timeout_ms}ms for previous ior-daemon{holder} to exit"
    ))
}
