//! Dynamic `dlopen("libdbus-1.so.3")` C-ABI types, constants, and symbol table
//! (zero build-time `-ldbus-1` dependency, zero crates.io external crates).

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;

pub const DBUS_BUS_SESSION: c_int = 0;

pub const DBUS_WATCH_READABLE: c_uint = 1;
pub const DBUS_WATCH_WRITABLE: c_uint = 2;
pub const DBUS_WATCH_ERROR: c_uint = 4;
pub const DBUS_WATCH_HANGUP: c_uint = 8;

pub const DBUS_HANDLER_RESULT_HANDLED: c_int = 0;
pub const DBUS_HANDLER_RESULT_NOT_YET_HANDLED: c_int = 1;

pub const DBUS_DISPATCH_DATA_REMAINS: c_int = 0;

pub const DBUS_NAME_FLAG_ALLOW_REPLACEMENT: c_uint = 1;
pub const DBUS_NAME_FLAG_REPLACE_EXISTING: c_uint = 2;
pub const DBUS_NAME_FLAG_DO_NOT_QUEUE: c_uint = 4;
pub const DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER: c_int = 1;
pub const DBUS_REQUEST_NAME_REPLY_ALREADY_OWNER: c_int = 4;

pub const DBUS_MESSAGE_TYPE_METHOD_CALL: c_int = 1;
pub const DBUS_MESSAGE_TYPE_SIGNAL: c_int = 4;

pub const DBUS_TYPE_BYTE: c_int = b'y' as c_int;
pub const DBUS_TYPE_BOOLEAN: c_int = b'b' as c_int;
pub const DBUS_TYPE_INT32: c_int = b'i' as c_int;
pub const DBUS_TYPE_UINT32: c_int = b'u' as c_int;
pub const DBUS_TYPE_UINT64: c_int = b't' as c_int;
pub const DBUS_TYPE_DOUBLE: c_int = b'd' as c_int;
pub const DBUS_TYPE_STRING: c_int = b's' as c_int;
pub const DBUS_TYPE_OBJECT_PATH: c_int = b'o' as c_int;
pub const DBUS_TYPE_ARRAY: c_int = b'a' as c_int;
pub const DBUS_TYPE_STRUCT: c_int = b'r' as c_int;
pub const DBUS_TYPE_VARIANT: c_int = b'v' as c_int;
pub const DBUS_TYPE_DICT_ENTRY: c_int = b'e' as c_int;

#[repr(C)]
pub struct DBusConnection {
    _private: [u8; 0],
}

#[repr(C)]
pub struct DBusMessage {
    _private: [u8; 0],
}

#[repr(C)]
pub struct DBusWatch {
    _private: [u8; 0],
}

#[repr(C)]
pub struct DBusTimeout {
    _private: [u8; 0],
}

#[repr(C)]
pub struct DBusError {
    pub name: *const c_char,
    pub message: *const c_char,
    pub _pad: [u64; 6],
}

#[repr(C)]
pub struct DBusMessageIter {
    pub _opaque: [u64; 16],
}

pub type FnAddWatch = extern "C" fn(*mut DBusWatch, *mut c_void) -> u32;
pub type FnRemoveWatch = extern "C" fn(*mut DBusWatch, *mut c_void);
pub type FnToggledWatch = extern "C" fn(*mut DBusWatch, *mut c_void);
pub type FnAddTimeout = extern "C" fn(*mut DBusTimeout, *mut c_void) -> u32;
pub type FnRemoveTimeout = extern "C" fn(*mut DBusTimeout, *mut c_void);
pub type FnToggledTimeout = extern "C" fn(*mut DBusTimeout, *mut c_void);
pub type FnFreeData = extern "C" fn(*mut c_void);
pub type FnMessageFilter =
    extern "C" fn(*mut DBusConnection, *mut DBusMessage, *mut c_void) -> c_int;

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

pub struct DBusApi {
    pub error_init: unsafe extern "C" fn(*mut DBusError),
    pub error_is_set: unsafe extern "C" fn(*const DBusError) -> u32,
    pub error_free: unsafe extern "C" fn(*mut DBusError),
    pub bus_get_private: unsafe extern "C" fn(c_int, *mut DBusError) -> *mut DBusConnection,
    pub connection_open_private:
        unsafe extern "C" fn(*const c_char, *mut DBusError) -> *mut DBusConnection,
    pub bus_register: unsafe extern "C" fn(*mut DBusConnection, *mut DBusError) -> u32,
    pub bus_request_name:
        unsafe extern "C" fn(*mut DBusConnection, *const c_char, c_uint, *mut DBusError) -> c_int,
    pub bus_add_match: unsafe extern "C" fn(*mut DBusConnection, *const c_char, *mut DBusError),
    pub bus_get_unique_name: unsafe extern "C" fn(*mut DBusConnection) -> *const c_char,
    pub connection_set_exit_on_disconnect: unsafe extern "C" fn(*mut DBusConnection, u32),
    pub connection_set_watch_functions: unsafe extern "C" fn(
        *mut DBusConnection,
        Option<FnAddWatch>,
        Option<FnRemoveWatch>,
        Option<FnToggledWatch>,
        *mut c_void,
        Option<FnFreeData>,
    ) -> u32,
    pub connection_set_timeout_functions: unsafe extern "C" fn(
        *mut DBusConnection,
        Option<FnAddTimeout>,
        Option<FnRemoveTimeout>,
        Option<FnToggledTimeout>,
        *mut c_void,
        Option<FnFreeData>,
    ) -> u32,
    pub connection_add_filter: unsafe extern "C" fn(
        *mut DBusConnection,
        FnMessageFilter,
        *mut c_void,
        Option<FnFreeData>,
    ) -> u32,
    pub connection_dispatch: unsafe extern "C" fn(*mut DBusConnection) -> c_int,
    pub connection_send:
        unsafe extern "C" fn(*mut DBusConnection, *mut DBusMessage, *mut u32) -> u32,
    pub connection_send_with_reply_and_block: unsafe extern "C" fn(
        *mut DBusConnection,
        *mut DBusMessage,
        c_int,
        *mut DBusError,
    ) -> *mut DBusMessage,
    pub connection_flush: unsafe extern "C" fn(*mut DBusConnection),
    pub connection_close: unsafe extern "C" fn(*mut DBusConnection),
    pub connection_unref: unsafe extern "C" fn(*mut DBusConnection),
    pub watch_get_unix_fd: unsafe extern "C" fn(*mut DBusWatch) -> c_int,
    pub watch_get_flags: unsafe extern "C" fn(*mut DBusWatch) -> c_uint,
    pub watch_get_enabled: unsafe extern "C" fn(*mut DBusWatch) -> u32,
    pub watch_handle: unsafe extern "C" fn(*mut DBusWatch, c_uint) -> u32,
    pub timeout_get_enabled: unsafe extern "C" fn(*mut DBusTimeout) -> u32,
    pub timeout_get_interval: unsafe extern "C" fn(*mut DBusTimeout) -> c_int,
    pub timeout_handle: unsafe extern "C" fn(*mut DBusTimeout) -> u32,
    pub message_new_method_call: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
    ) -> *mut DBusMessage,
    pub message_new_method_return: unsafe extern "C" fn(*mut DBusMessage) -> *mut DBusMessage,
    pub message_new_error:
        unsafe extern "C" fn(*mut DBusMessage, *const c_char, *const c_char) -> *mut DBusMessage,
    pub message_new_signal:
        unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> *mut DBusMessage,
    pub message_set_destination: unsafe extern "C" fn(*mut DBusMessage, *const c_char) -> u32,
    pub message_ref: unsafe extern "C" fn(*mut DBusMessage) -> *mut DBusMessage,
    pub message_unref: unsafe extern "C" fn(*mut DBusMessage),
    pub message_get_type: unsafe extern "C" fn(*mut DBusMessage) -> c_int,
    pub message_get_path: unsafe extern "C" fn(*mut DBusMessage) -> *const c_char,
    pub message_get_interface: unsafe extern "C" fn(*mut DBusMessage) -> *const c_char,
    pub message_get_member: unsafe extern "C" fn(*mut DBusMessage) -> *const c_char,
    pub message_get_sender: unsafe extern "C" fn(*mut DBusMessage) -> *const c_char,
    pub message_iter_init: unsafe extern "C" fn(*mut DBusMessage, *mut DBusMessageIter) -> u32,
    pub message_iter_get_arg_type: unsafe extern "C" fn(*mut DBusMessageIter) -> c_int,
    pub message_iter_next: unsafe extern "C" fn(*mut DBusMessageIter) -> u32,
    pub message_iter_recurse: unsafe extern "C" fn(*mut DBusMessageIter, *mut DBusMessageIter),
    pub message_iter_get_basic: unsafe extern "C" fn(*mut DBusMessageIter, *mut c_void),
    pub message_iter_init_append: unsafe extern "C" fn(*mut DBusMessage, *mut DBusMessageIter),
    pub message_iter_append_basic:
        unsafe extern "C" fn(*mut DBusMessageIter, c_int, *const c_void) -> u32,
    pub message_iter_open_container: unsafe extern "C" fn(
        *mut DBusMessageIter,
        c_int,
        *const c_char,
        *mut DBusMessageIter,
    ) -> u32,
    pub message_iter_close_container:
        unsafe extern "C" fn(*mut DBusMessageIter, *mut DBusMessageIter) -> u32,
    pub message_iter_append_fixed_array:
        unsafe extern "C" fn(*mut DBusMessageIter, c_int, *const c_void, c_int) -> u32,
}

unsafe impl Send for DBusApi {}
unsafe impl Sync for DBusApi {}

unsafe fn load_sym<T: Copy>(h: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(h, name.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

fn load_once() -> Option<DBusApi> {
    unsafe {
        let h = dlopen(c"libdbus-1.so.3".as_ptr(), RTLD_LAZY);
        if h.is_null() {
            return None;
        }
        Some(DBusApi {
            error_init: load_sym(h, c"dbus_error_init")?,
            error_is_set: load_sym(h, c"dbus_error_is_set")?,
            error_free: load_sym(h, c"dbus_error_free")?,
            bus_get_private: load_sym(h, c"dbus_bus_get_private")?,
            connection_open_private: load_sym(h, c"dbus_connection_open_private")?,
            bus_register: load_sym(h, c"dbus_bus_register")?,
            bus_request_name: load_sym(h, c"dbus_bus_request_name")?,
            bus_add_match: load_sym(h, c"dbus_bus_add_match")?,
            bus_get_unique_name: load_sym(h, c"dbus_bus_get_unique_name")?,
            connection_set_exit_on_disconnect: load_sym(
                h,
                c"dbus_connection_set_exit_on_disconnect",
            )?,
            connection_set_watch_functions: load_sym(h, c"dbus_connection_set_watch_functions")?,
            connection_set_timeout_functions: load_sym(
                h,
                c"dbus_connection_set_timeout_functions",
            )?,
            connection_add_filter: load_sym(h, c"dbus_connection_add_filter")?,
            connection_dispatch: load_sym(h, c"dbus_connection_dispatch")?,
            connection_send: load_sym(h, c"dbus_connection_send")?,
            connection_send_with_reply_and_block: load_sym(
                h,
                c"dbus_connection_send_with_reply_and_block",
            )?,
            connection_flush: load_sym(h, c"dbus_connection_flush")?,
            connection_close: load_sym(h, c"dbus_connection_close")?,
            connection_unref: load_sym(h, c"dbus_connection_unref")?,
            watch_get_unix_fd: load_sym(h, c"dbus_watch_get_unix_fd")?,
            watch_get_flags: load_sym(h, c"dbus_watch_get_flags")?,
            watch_get_enabled: load_sym(h, c"dbus_watch_get_enabled")?,
            watch_handle: load_sym(h, c"dbus_watch_handle")?,
            timeout_get_enabled: load_sym(h, c"dbus_timeout_get_enabled")?,
            timeout_get_interval: load_sym(h, c"dbus_timeout_get_interval")?,
            timeout_handle: load_sym(h, c"dbus_timeout_handle")?,
            message_new_method_call: load_sym(h, c"dbus_message_new_method_call")?,
            message_new_method_return: load_sym(h, c"dbus_message_new_method_return")?,
            message_new_error: load_sym(h, c"dbus_message_new_error")?,
            message_new_signal: load_sym(h, c"dbus_message_new_signal")?,
            message_set_destination: load_sym(h, c"dbus_message_set_destination")?,
            message_ref: load_sym(h, c"dbus_message_ref")?,
            message_unref: load_sym(h, c"dbus_message_unref")?,
            message_get_type: load_sym(h, c"dbus_message_get_type")?,
            message_get_path: load_sym(h, c"dbus_message_get_path")?,
            message_get_interface: load_sym(h, c"dbus_message_get_interface")?,
            message_get_member: load_sym(h, c"dbus_message_get_member")?,
            message_get_sender: load_sym(h, c"dbus_message_get_sender")?,
            message_iter_init: load_sym(h, c"dbus_message_iter_init")?,
            message_iter_get_arg_type: load_sym(h, c"dbus_message_iter_get_arg_type")?,
            message_iter_next: load_sym(h, c"dbus_message_iter_next")?,
            message_iter_recurse: load_sym(h, c"dbus_message_iter_recurse")?,
            message_iter_get_basic: load_sym(h, c"dbus_message_iter_get_basic")?,
            message_iter_init_append: load_sym(h, c"dbus_message_iter_init_append")?,
            message_iter_append_basic: load_sym(h, c"dbus_message_iter_append_basic")?,
            message_iter_open_container: load_sym(h, c"dbus_message_iter_open_container")?,
            message_iter_close_container: load_sym(h, c"dbus_message_iter_close_container")?,
            message_iter_append_fixed_array: load_sym(h, c"dbus_message_iter_append_fixed_array")?,
        })
    }
}

/// Returns cached dynamic `libdbus-1.so.3` API table.
pub fn dbus_api() -> Option<&'static DBusApi> {
    static API: OnceLock<Option<DBusApi>> = OnceLock::new();
    API.get_or_init(load_once).as_ref()
}
