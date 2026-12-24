//! Non-blocking `DBusBus` lifecycle, epoll watch integration, and inbox queuing.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Always heap-pinned in `Box<DBusBus>` so libdbus watch/timeout/filter
//! `user_data` pointers stay stable for the connection's entire lifetime.

use std::collections::VecDeque;
use std::ffi::{c_int, c_void, CStr, CString};
use std::os::fd::RawFd;
use std::ptr;

pub use crate::dbus_api::*;
use crate::sys_ffi::{EPOLL_ERR, EPOLL_HUP, EPOLL_IN, EPOLL_OUT};

/// Heap-pinned non-blocking `DBusConnection` + watch/timeout/inbox state.
pub struct DBusBus {
    pub conn: *mut DBusConnection,
    pub watches: Vec<*mut DBusWatch>,
    pub timeouts: Vec<*mut DBusTimeout>,
    pub watches_dirty: bool,
    pub timeouts_dirty: bool,
    pub inbox: VecDeque<*mut DBusMessage>,
    pub inbox_enabled: bool,
    pub name_owner_watch_installed: bool,
}

impl Drop for DBusBus {
    fn drop(&mut self) {
        disconnect_bus(self);
    }
}

/// Connects a private non-blocking session bus handle (`DBUS_SESSION_BUS_ADDRESS`).
pub fn connect_session() -> Result<Box<DBusBus>, String> {
    let api = dbus_api().ok_or_else(|| "libdbus-1.so.3 unavailable".to_string())?;
    let mut err = new_error();
    let conn = unsafe { (api.bus_get_private)(DBUS_BUS_SESSION, &mut err) };
    if conn.is_null() {
        let msg = take_error_string(api, &mut err);
        return Err(format!("dbus_bus_get_private failed: {msg}"));
    }
    unsafe { (api.error_free)(&mut err) };
    init_bus_box(api, conn)
}

/// Connects a private non-blocking bus to an explicit address (isolated tests).
pub fn connect_address(addr: &str) -> Result<Box<DBusBus>, String> {
    let api = dbus_api().ok_or_else(|| "libdbus-1.so.3 unavailable".to_string())?;
    let caddr = CString::new(addr).map_err(|_| "invalid dbus address".to_string())?;
    let mut err = new_error();
    let conn = unsafe { (api.connection_open_private)(caddr.as_ptr(), &mut err) };
    if conn.is_null() {
        let msg = take_error_string(api, &mut err);
        return Err(format!("dbus_connection_open_private failed: {msg}"));
    }
    if unsafe { (api.bus_register)(conn, &mut err) } == 0 {
        let msg = take_error_string(api, &mut err);
        unsafe {
            (api.connection_close)(conn);
            (api.connection_unref)(conn);
        }
        return Err(format!("dbus_bus_register failed: {msg}"));
    }
    unsafe { (api.error_free)(&mut err) };
    init_bus_box(api, conn)
}

/// Enables server-mode inbox collection for inbound `METHOD_CALL` and `SIGNAL`
/// messages, avoiding re-entrant C callbacks into `DaemonController`.
pub fn enable_server_inbox(bus: &mut DBusBus) -> bool {
    if bus.inbox_enabled || bus.conn.is_null() {
        return bus.inbox_enabled;
    }
    let Some(api) = dbus_api() else {
        return false;
    };
    let data = (bus as *mut DBusBus).cast::<c_void>();
    if unsafe { (api.connection_add_filter)(bus.conn, on_inbox_filter, data, None) } != 0 {
        bus.inbox_enabled = true;
        true
    } else {
        false
    }
}

/// Drains all queued inbound `DBusMessage*` (caller MUST call [`unref_message`]).
pub fn drain_inbox(bus: &mut DBusBus) -> Vec<*mut DBusMessage> {
    bus.inbox.drain(..).collect()
}

/// Releases one `DBusMessage*` reference safely.
///
/// # Safety
/// `msg` must be a valid `DBusMessage*` returned by [`drain_inbox`] or libdbus.
pub unsafe fn unref_message(msg: *mut DBusMessage) {
    if !msg.is_null() {
        if let Some(api) = dbus_api() {
            (api.message_unref)(msg);
        }
    }
}

/// Requests ownership of a well-known D-Bus name.
pub fn request_name(bus: &DBusBus, name: &str, flags: u32) -> Result<c_int, String> {
    let api = dbus_api().ok_or_else(|| "libdbus-1.so.3 unavailable".to_string())?;
    let cname = CString::new(name).map_err(|_| "invalid bus name".to_string())?;
    let mut err = new_error();
    let res = unsafe { (api.bus_request_name)(bus.conn, cname.as_ptr(), flags, &mut err) };
    if res < 0 || unsafe { (api.error_is_set)(&err) != 0 } {
        let msg = take_error_string(api, &mut err);
        return Err(format!("dbus_bus_request_name({name}) failed: {msg}"));
    }
    unsafe { (api.error_free)(&mut err) };
    Ok(res)
}

/// Subscribes to a D-Bus signal match rule (e.g. `NameOwnerChanged`).
pub fn add_match(bus: &DBusBus, rule: &str) -> Result<(), String> {
    let api = dbus_api().ok_or_else(|| "libdbus-1.so.3 unavailable".to_string())?;
    let crule = CString::new(rule).map_err(|_| "invalid match rule".to_string())?;
    let mut err = new_error();
    unsafe { (api.bus_add_match)(bus.conn, crule.as_ptr(), &mut err) };
    if unsafe { (api.error_is_set)(&err) != 0 } {
        return Err(take_error_string(api, &mut err));
    }
    unsafe { (api.error_free)(&mut err) };
    Ok(())
}

/// Subscribes to `org.freedesktop.DBus::NameOwnerChanged` at most once per bus
/// connection so Fcitx and IBus portals never register duplicate match rules.
pub fn ensure_name_owner_watch(bus: &mut DBusBus) -> Result<(), String> {
    if bus.name_owner_watch_installed {
        return Ok(());
    }
    add_match(
        bus,
        "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged'",
    )?;
    bus.name_owner_watch_installed = true;
    Ok(())
}

/// Returns this connection's unique bus name (e.g. `:1.42`).
pub fn unique_name(bus: &DBusBus) -> Option<String> {
    let api = dbus_api()?;
    let p = unsafe { (api.bus_get_unique_name)(bus.conn) };
    (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
}

/// Returns enabled `(fd, epoll_events)` pairs for registering into `sys_loop`.
pub fn active_watch_fds(bus: &DBusBus) -> Vec<(RawFd, u32)> {
    let Some(api) = dbus_api() else {
        return Vec::new();
    };
    let mut out: Vec<(RawFd, u32)> = Vec::new();
    for &w in &bus.watches {
        if unsafe { (api.watch_get_enabled)(w) } == 0 {
            continue;
        }
        let fd = unsafe { (api.watch_get_unix_fd)(w) };
        if fd < 0 {
            continue;
        }
        let wflags = unsafe { (api.watch_get_flags)(w) };
        let mut ev = 0u32;
        if (wflags & DBUS_WATCH_READABLE) != 0 {
            ev |= EPOLL_IN;
        }
        if (wflags & DBUS_WATCH_WRITABLE) != 0 {
            ev |= EPOLL_OUT;
        }
        if let Some(existing) = out.iter_mut().find(|(efd, _)| *efd == fd) {
            existing.1 |= ev;
        } else if ev != 0 {
            out.push((fd, ev));
        }
    }
    out
}

/// Feeds an epoll readiness event into matching `DBusWatch`es and dispatches
/// all queued inbound messages without blocking.
pub fn handle_fd_ready(bus: &mut DBusBus, fd: RawFd, epoll_events: u32) {
    let Some(api) = dbus_api() else {
        return;
    };
    let mut flags = 0u32;
    if (epoll_events & EPOLL_IN) != 0 {
        flags |= DBUS_WATCH_READABLE;
    }
    if (epoll_events & EPOLL_OUT) != 0 {
        flags |= DBUS_WATCH_WRITABLE;
    }
    if (epoll_events & EPOLL_ERR) != 0 {
        flags |= DBUS_WATCH_ERROR;
    }
    if (epoll_events & EPOLL_HUP) != 0 {
        flags |= DBUS_WATCH_HANGUP;
    }
    let snapshot = bus.watches.clone();
    for w in snapshot {
        if unsafe { (api.watch_get_enabled)(w) != 0 && (api.watch_get_unix_fd)(w) == fd } {
            let wf = unsafe { (api.watch_get_flags)(w) };
            let relevant = flags & (wf | DBUS_WATCH_ERROR | DBUS_WATCH_HANGUP);
            if relevant != 0 {
                unsafe {
                    let _ = (api.watch_handle)(w, relevant);
                }
            }
        }
    }
    dispatch_pending(bus);
}

/// Drains all buffered inbound D-Bus messages into `bus.inbox` and flushes.
pub fn dispatch_pending(bus: &DBusBus) {
    let Some(api) = dbus_api() else {
        return;
    };
    if bus.conn.is_null() {
        return;
    }
    unsafe {
        while (api.connection_dispatch)(bus.conn) == DBUS_DISPATCH_DATA_REMAINS {}
        (api.connection_flush)(bus.conn);
    }
}

/// Returns the shortest enabled `DBusTimeout` interval (ms), or `None` when
/// no timeout is enabled so the daemon sleeps with 0 Hz idle wakeups.
pub fn next_timeout_interval_ms(bus: &DBusBus) -> Option<u64> {
    let api = dbus_api()?;
    let mut best: Option<u64> = None;
    for &t in &bus.timeouts {
        if unsafe { (api.timeout_get_enabled)(t) == 0 } {
            continue;
        }
        let raw_ms = unsafe { (api.timeout_get_interval)(t) };
        let ms = if raw_ms <= 0 { 10 } else { raw_ms as u64 };
        best = Some(best.map_or(ms, |prev| prev.min(ms)));
    }
    best
}

/// Handles enabled `DBusTimeout`s (called on-demand when `TOK_TIMER_DBUS_TIMEOUT` fires).
pub fn handle_timeouts(bus: &mut DBusBus) {
    let Some(api) = dbus_api() else {
        return;
    };
    let snapshot = bus.timeouts.clone();
    for t in snapshot {
        if unsafe { (api.timeout_get_enabled)(t) != 0 } {
            unsafe {
                let _ = (api.timeout_handle)(t);
            }
        }
    }
    bus.timeouts_dirty = true;
}

/// Disconnects and unrefs the private `DBusConnection` cleanly.
pub fn disconnect_bus(bus: &mut DBusBus) {
    for msg in bus.inbox.drain(..) {
        unsafe { unref_message(msg) };
    }
    if bus.conn.is_null() {
        return;
    }
    if let Some(api) = dbus_api() {
        unsafe {
            let _ = (api.connection_set_watch_functions)(
                bus.conn,
                None,
                None,
                None,
                ptr::null_mut(),
                None,
            );
            let _ = (api.connection_set_timeout_functions)(
                bus.conn,
                None,
                None,
                None,
                ptr::null_mut(),
                None,
            );
            (api.connection_close)(bus.conn);
            (api.connection_unref)(bus.conn);
        }
    }
    bus.conn = ptr::null_mut();
    bus.watches.clear();
    bus.timeouts.clear();
    bus.watches_dirty = false;
    bus.timeouts_dirty = false;
}

pub fn new_error() -> DBusError {
    let mut err = DBusError {
        name: ptr::null(),
        message: ptr::null(),
        _pad: [0; 6],
    };
    if let Some(api) = dbus_api() {
        unsafe { (api.error_init)(&mut err) };
    }
    err
}

pub fn take_error_string(api: &DBusApi, err: &mut DBusError) -> String {
    let text = if !err.message.is_null() {
        unsafe { CStr::from_ptr(err.message) }
            .to_string_lossy()
            .into_owned()
    } else if !err.name.is_null() {
        unsafe { CStr::from_ptr(err.name) }
            .to_string_lossy()
            .into_owned()
    } else {
        "unknown dbus error".to_string()
    };
    unsafe { (api.error_free)(err) };
    text
}

fn init_bus_box(api: &DBusApi, conn: *mut DBusConnection) -> Result<Box<DBusBus>, String> {
    let mut bus = Box::new(DBusBus {
        conn,
        watches: Vec::new(),
        timeouts: Vec::new(),
        watches_dirty: true,
        timeouts_dirty: true,
        inbox: VecDeque::new(),
        inbox_enabled: false,
        name_owner_watch_installed: false,
    });
    let data = (&mut *bus as *mut DBusBus).cast::<c_void>();
    unsafe {
        (api.connection_set_exit_on_disconnect)(conn, 0);
        let _ = (api.connection_set_watch_functions)(
            conn,
            Some(on_add_watch),
            Some(on_remove_watch),
            Some(on_toggle_watch),
            data,
            None,
        );
        let _ = (api.connection_set_timeout_functions)(
            conn,
            Some(on_add_timeout),
            Some(on_remove_timeout),
            Some(on_toggle_timeout),
            data,
            None,
        );
    }
    Ok(bus)
}

extern "C" fn on_inbox_filter(
    _: *mut DBusConnection,
    msg: *mut DBusMessage,
    data: *mut c_void,
) -> c_int {
    if data.is_null() || msg.is_null() {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    }
    let Some(api) = dbus_api() else {
        return DBUS_HANDLER_RESULT_NOT_YET_HANDLED;
    };
    let kind = unsafe { (api.message_get_type)(msg) };
    if kind == DBUS_MESSAGE_TYPE_METHOD_CALL || kind == DBUS_MESSAGE_TYPE_SIGNAL {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        unsafe { (api.message_ref)(msg) };
        bus.inbox.push_back(msg);
        return DBUS_HANDLER_RESULT_HANDLED;
    }
    DBUS_HANDLER_RESULT_NOT_YET_HANDLED
}

extern "C" fn on_add_watch(w: *mut DBusWatch, data: *mut c_void) -> u32 {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        if !bus.watches.contains(&w) {
            bus.watches.push(w);
        }
        bus.watches_dirty = true;
    }
    1
}

extern "C" fn on_remove_watch(w: *mut DBusWatch, data: *mut c_void) {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        bus.watches.retain(|&x| x != w);
        bus.watches_dirty = true;
    }
}

extern "C" fn on_toggle_watch(_: *mut DBusWatch, data: *mut c_void) {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        bus.watches_dirty = true;
    }
}

extern "C" fn on_add_timeout(t: *mut DBusTimeout, data: *mut c_void) -> u32 {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        if !bus.timeouts.contains(&t) {
            bus.timeouts.push(t);
        }
        bus.timeouts_dirty = true;
    }
    1
}

extern "C" fn on_remove_timeout(t: *mut DBusTimeout, data: *mut c_void) {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        bus.timeouts.retain(|&x| x != t);
        bus.timeouts_dirty = true;
    }
}

extern "C" fn on_toggle_timeout(_: *mut DBusTimeout, data: *mut c_void) {
    if !data.is_null() {
        let bus = unsafe { &mut *data.cast::<DBusBus>() };
        bus.timeouts_dirty = true;
    }
}
