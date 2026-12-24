//! Unix domain socket control IPC (`$XDG_RUNTIME_DIR/ior-daemon.sock`, `0600`)
//! and live non-intrusive `--doctor` diagnostics (zero external crates).
//!
//! Pure-functional `struct` + free functions (0 `class`).

use std::env;
use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::cui_x11;
use crate::dbus_ffi;
use crate::sys_ffi::{poll, PollFd, POLLIN};
use crate::wl_session::{self, WlImMode};
use crate::xim_ffi;

extern "C" {
    fn getuid() -> u32;
}

/// Parsed single-line control IPC command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtlCommand {
    Status,
    Reload,
    Toggle,
    Doctor,
    Unknown(String),
}

/// Runtime status snapshot returned by `--status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub pid: u32,
    pub wayland_mode: &'static str,
    pub dbus_fcitx: bool,
    pub dbus_ibus: bool,
    pub xim_name: String,
    pub has_cui_wl: bool,
    pub has_cui_x11: bool,
    pub has_tray: bool,
    pub ascii_mode: bool,
    pub full_width: bool,
    pub voice_phase: u32,
    pub opencoder_phase: u32,
    pub ic_count: usize,
    pub focused_ic: Option<u64>,
}

/// Diagnostic probe report produced by `--doctor` (100% non-intrusive).
#[derive(Debug, Clone, PartialEq)]
pub struct DoctorReport {
    pub wayland_display: String,
    pub wayland_mode: WlImMode,
    pub wayland_panel_v1: bool,
    pub wayland_layer_shell: bool,
    pub x11_display: String,
    pub x11_depth: u8,
    pub x11_dpi_scale: f64,
    pub dbus_session: String,
    pub has_libdbus: bool,
    pub has_libxcb_imdkit: bool,
    pub socket_path: String,
    pub daemon_running: bool,
    pub conflicts: Vec<String>,
}

/// Non-blocking Unix socket control listener (`0600`, removed cleanly on `Drop`).
pub struct CtlServer {
    pub listener: UnixListener,
    pub path: PathBuf,
}

impl Drop for CtlServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Resolves `$XDG_RUNTIME_DIR/ior-daemon.sock` (fallback `/tmp/ior-daemon-<uid>.sock`).
pub fn default_socket_path() -> PathBuf {
    if let Ok(dir) = env::var("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("ior-daemon.sock");
        }
    }
    let uid = unsafe { getuid() };
    PathBuf::from(format!("/tmp/ior-daemon-{uid}.sock"))
}

/// Parses one trimmed control command line.
pub fn parse_ctl_command(line: &str) -> CtlCommand {
    match line.trim() {
        "status" => CtlCommand::Status,
        "reload" => CtlCommand::Reload,
        "toggle" => CtlCommand::Toggle,
        "doctor" => CtlCommand::Doctor,
        other => CtlCommand::Unknown(other.to_string()),
    }
}

/// Binds a non-blocking Unix domain socket at `path` with strict `0600` mode.
pub fn bind_ctl_server(path: &Path) -> Result<CtlServer, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create socket dir {}: {e}", parent.display()))?;
    }
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    let listener = UnixListener::bind(path)
        .map_err(|e| format!("failed to bind control socket {}: {e}", path.display()))?;
    fs::set_permissions(path, Permissions::from_mode(0o600))
        .map_err(|e| format!("failed to chmod 0600 {}: {e}", path.display()))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to set nonblocking socket: {e}"))?;
    Ok(CtlServer {
        listener,
        path: path.to_path_buf(),
    })
}

/// Returns the listening socket fd for `sys_loop` epoll registration.
pub fn ctl_fd(srv: &CtlServer) -> RawFd {
    srv.listener.as_raw_fd()
}

/// Accepts all pending control connections and reads their command line with
/// strict short timeout (`25 ms`) and `256`-byte cap so a slow peer never
/// stalls the main input event loop.
pub fn accept_pending(srv: &CtlServer) -> Vec<(UnixStream, CtlCommand)> {
    const MAX_CMD_BYTES: u64 = 256;
    let mut out = Vec::new();
    loop {
        match srv.listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(25)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
                let mut line = String::new();
                let mut reader = BufReader::new((&stream).take(MAX_CMD_BYTES));
                if reader.read_line(&mut line).is_ok() && !line.is_empty() {
                    out.push((stream, parse_ctl_command(&line)));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
    out
}

/// Writes one JSON line reply to a control client stream.
pub fn write_json_reply(mut stream: UnixStream, json: &str) {
    let _ = writeln!(stream, "{json}");
    let _ = stream.flush();
}

/// Sends a single control command (`status`/`reload`/`toggle`/`doctor`) to `path`.
pub fn send_ctl_command(path: &Path, cmd: &str) -> Result<String, String> {
    let mut stream = UnixStream::connect(path).map_err(|e| {
        format!(
            "cannot connect to ior-daemon socket {} ({e}); is ior-daemon running?",
            path.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    writeln!(stream, "{cmd}").map_err(|e| format!("failed to send '{cmd}': {e}"))?;
    let _ = stream.flush();
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .map_err(|e| format!("failed to read reply for '{cmd}': {e}"))?;
    Ok(line.trim().to_string())
}

/// Formats [`StatusReport`] as compact valid JSON.
pub fn format_status_json(r: &StatusReport) -> String {
    let focused = r
        .focused_ic
        .map_or_else(|| "null".to_string(), |id| id.to_string());
    format!(
        concat!(
            "{{\"ok\":true,\"pid\":{},\"wayland_mode\":\"{}\",\"dbus_fcitx\":{},\"dbus_ibus\":{},",
            "\"xim_name\":\"{}\",\"has_cui_wl\":{},\"has_cui_x11\":{},\"has_tray\":{},",
            "\"ascii_mode\":{},\"full_width\":{},\"voice_phase\":{},\"opencoder_phase\":{},",
            "\"ic_count\":{},\"focused_ic\":{}}}"
        ),
        r.pid,
        json_escape(r.wayland_mode),
        r.dbus_fcitx,
        r.dbus_ibus,
        json_escape(&r.xim_name),
        r.has_cui_wl,
        r.has_cui_x11,
        r.has_tray,
        r.ascii_mode,
        r.full_width,
        r.voice_phase,
        r.opencoder_phase,
        r.ic_count,
        focused
    )
}

/// Runs a 100% non-intrusive system diagnostic probe for `--doctor`.
pub fn collect_doctor_report(sock_path: &Path) -> DoctorReport {
    collect_doctor_report_with_running(sock_path, None)
}

/// Runs `--doctor` probe with optional pre-known daemon running state (avoids self-connect).
pub fn collect_doctor_report_with_running(
    sock_path: &Path,
    known_running: Option<bool>,
) -> DoctorReport {
    let wayland_display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let x11_display = env::var("DISPLAY").unwrap_or_default();
    let dbus_session = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();

    let (mut wayland_mode, mut wayland_panel_v1, mut wayland_layer_shell) =
        (WlImMode::None, false, false);
    if !wayland_display.is_empty() {
        if let Ok(mut sess) = wl_session::connect_wayland_probe() {
            if let Some(fd) = wl_session::display_fd(&sess) {
                let deadline = Instant::now() + Duration::from_millis(400);
                while !sess.negotiated && Instant::now() < deadline {
                    let mut pfd = PollFd {
                        fd,
                        events: POLLIN,
                        revents: 0,
                    };
                    if unsafe { poll(&mut pfd, 1, 40) } > 0
                        && !wl_session::dispatch_wayland_fd(&mut sess)
                    {
                        break;
                    }
                }
            }
            wayland_mode = sess.mode;
            wayland_panel_v1 = sess.globals.panel_v1_name.is_some();
            wayland_layer_shell = !sess.globals.layer_shell_v1.is_null();
            wl_session::destroy_session(&mut sess);
        }
    }

    let (mut x11_depth, mut x11_dpi_scale) = (0u8, 0.0f64);
    if !x11_display.is_empty() {
        if let Some(mut x11) = cui_x11::init_cui_x11_for_display(Some(&x11_display)) {
            x11_depth = x11.depth;
            x11_dpi_scale = x11.dpi_scale;
            cui_x11::destroy_cui_x11(&mut x11);
        }
    }

    let daemon_running =
        known_running.unwrap_or_else(|| send_ctl_command(sock_path, "status").is_ok());
    DoctorReport {
        wayland_display,
        wayland_mode,
        wayland_panel_v1,
        wayland_layer_shell,
        x11_display,
        x11_depth,
        x11_dpi_scale,
        dbus_session,
        has_libdbus: dbus_ffi::dbus_api().is_some(),
        has_libxcb_imdkit: xim_ffi::xim_api().is_some(),
        socket_path: sock_path.display().to_string(),
        daemon_running,
        conflicts: scan_conflicting_imes(),
    }
}

/// Formats [`DoctorReport`] as human-readable CLI diagnostics.
pub fn format_doctor_text(r: &DoctorReport) -> String {
    let wl = if r.wayland_display.is_empty() {
        "<unset>"
    } else {
        &r.wayland_display
    };
    let x11 = if r.x11_display.is_empty() {
        "<unset>"
    } else {
        &r.x11_display
    };
    let dbus = if r.dbus_session.is_empty() {
        "<unset>"
    } else {
        &r.dbus_session
    };
    let conflicts = if r.conflicts.is_empty() {
        "none".to_string()
    } else {
        r.conflicts.join(", ")
    };
    format!(
        "ior-daemon doctor\n  WAYLAND_DISPLAY:  {wl} (im={:?}, panel_v1={}, layer_shell={})\n  DISPLAY:          {x11} (depth={}, xft_dpi_scale={:.2})\n  DBUS_SESSION:     {dbus} (libdbus={})\n  XIM_LIBRARY:      libxcb-imdkit={}\n  CONTROL_SOCKET:   {} (running={})\n  CONFLICT_PROCS:   {conflicts}\n",
        r.wayland_mode,
        r.wayland_panel_v1,
        r.wayland_layer_shell,
        r.x11_depth,
        r.x11_dpi_scale,
        r.has_libdbus,
        r.has_libxcb_imdkit,
        r.socket_path,
        r.daemon_running,
    )
}

/// Formats [`DoctorReport`] as compact JSON.
pub fn format_doctor_json(r: &DoctorReport) -> String {
    let conf: Vec<String> = r
        .conflicts
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect();
    format!(
        concat!(
            "{{\"ok\":true,\"wayland_mode\":\"{:?}\",\"wayland_panel_v1\":{},\"wayland_layer_shell\":{},",
            "\"x11_depth\":{},\"x11_dpi_scale\":{:.2},\"has_libdbus\":{},\"has_libxcb_imdkit\":{},",
            "\"daemon_running\":{},\"conflicts\":[{}]}}"
        ),
        r.wayland_mode,
        r.wayland_panel_v1,
        r.wayland_layer_shell,
        r.x11_depth,
        r.x11_dpi_scale,
        r.has_libdbus,
        r.has_libxcb_imdkit,
        r.daemon_running,
        conf.join(",")
    )
}

/// Scans `/proc/<pid>/comm` for running `fcitx5` or `ibus-daemon` without spawning subprocesses.
pub fn scan_conflicting_imes() -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid_str = name.to_string_lossy();
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
            let proc_name = comm.trim();
            if proc_name == "fcitx5" || proc_name == "ibus-daemon" {
                found.push(format!("{proc_name}(pid={pid_str})"));
            }
        }
    }
    found.sort();
    found
}

/// Formats an error JSON reply with escaped message text.
pub fn format_error_json(msg: &str) -> String {
    format!("{{\"ok\":false,\"error\":\"{}\"}}", json_escape(msg))
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}
