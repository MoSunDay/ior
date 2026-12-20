//! Ergonomic pure-Rust D-Bus message inspection, iterator decoding, and reply/signal
//! encoding helpers built on `dbus_ffi` (shared by Fcitx, IBus, and SNI tray).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

use crate::dbus_ffi::{
    dbus_api, DBusApi, DBusBus, DBusMessage, DBusMessageIter, DBUS_TYPE_ARRAY, DBUS_TYPE_BOOLEAN,
    DBUS_TYPE_BYTE, DBUS_TYPE_DOUBLE, DBUS_TYPE_INT32, DBUS_TYPE_OBJECT_PATH, DBUS_TYPE_STRING,
    DBUS_TYPE_STRUCT, DBUS_TYPE_UINT32, DBUS_TYPE_UINT64, DBUS_TYPE_VARIANT,
};

pub fn new_iter() -> DBusMessageIter {
    DBusMessageIter { _opaque: [0; 16] }
}

/// Reads a C string header pointer from `DBusMessage` as owned `Option<String>`.
pub unsafe fn msg_str(p: *const c_char) -> Option<String> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
}

pub unsafe fn msg_type(api: &DBusApi, msg: *mut DBusMessage) -> c_int {
    (api.message_get_type)(msg)
}

pub unsafe fn msg_path(api: &DBusApi, msg: *mut DBusMessage) -> Option<String> {
    msg_str((api.message_get_path)(msg))
}

pub unsafe fn msg_interface(api: &DBusApi, msg: *mut DBusMessage) -> Option<String> {
    msg_str((api.message_get_interface)(msg))
}

pub unsafe fn msg_member(api: &DBusApi, msg: *mut DBusMessage) -> Option<String> {
    msg_str((api.message_get_member)(msg))
}

pub unsafe fn msg_sender(api: &DBusApi, msg: *mut DBusMessage) -> Option<String> {
    msg_str((api.message_get_sender)(msg))
}

pub unsafe fn iter_init(api: &DBusApi, msg: *mut DBusMessage) -> Option<DBusMessageIter> {
    let mut it = new_iter();
    ((api.message_iter_init)(msg, &mut it) != 0).then_some(it)
}

pub unsafe fn iter_read_u32(api: &DBusApi, it: &mut DBusMessageIter) -> Option<u32> {
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_UINT32 {
        return None;
    }
    let mut v = 0u32;
    (api.message_iter_get_basic)(it, (&mut v as *mut u32).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    Some(v)
}

pub unsafe fn iter_read_i32(api: &DBusApi, it: &mut DBusMessageIter) -> Option<i32> {
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_INT32 {
        return None;
    }
    let mut v = 0i32;
    (api.message_iter_get_basic)(it, (&mut v as *mut i32).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    Some(v)
}

pub unsafe fn iter_read_u64(api: &DBusApi, it: &mut DBusMessageIter) -> Option<u64> {
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_UINT64 {
        return None;
    }
    let mut v = 0u64;
    (api.message_iter_get_basic)(it, (&mut v as *mut u64).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    Some(v)
}

pub unsafe fn iter_read_f64(api: &DBusApi, it: &mut DBusMessageIter) -> Option<f64> {
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_DOUBLE {
        return None;
    }
    let mut v = 0.0f64;
    (api.message_iter_get_basic)(it, (&mut v as *mut f64).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    Some(v)
}

pub unsafe fn iter_read_bool(api: &DBusApi, it: &mut DBusMessageIter) -> Option<bool> {
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_BOOLEAN {
        return None;
    }
    let mut v = 0u32;
    (api.message_iter_get_basic)(it, (&mut v as *mut u32).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    Some(v != 0)
}

pub unsafe fn iter_read_string(api: &DBusApi, it: &mut DBusMessageIter) -> Option<String> {
    let t = (api.message_iter_get_arg_type)(it);
    if t != DBUS_TYPE_STRING && t != DBUS_TYPE_OBJECT_PATH {
        return None;
    }
    let mut p: *const c_char = ptr::null();
    (api.message_iter_get_basic)(it, (&mut p as *mut *const c_char).cast::<c_void>());
    let _ = (api.message_iter_next)(it);
    msg_str(p)
}

/// Reads an `a(ss)` array of `(key, value)` pairs (Fcitx `CreateInputContext`).
pub unsafe fn iter_read_ss_pairs(api: &DBusApi, it: &mut DBusMessageIter) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if (api.message_iter_get_arg_type)(it) != DBUS_TYPE_ARRAY {
        return pairs;
    }
    let mut arr = new_iter();
    (api.message_iter_recurse)(it, &mut arr);
    while (api.message_iter_get_arg_type)(&mut arr) == DBUS_TYPE_STRUCT {
        let mut st = new_iter();
        (api.message_iter_recurse)(&mut arr, &mut st);
        if let (Some(k), Some(v)) = (
            iter_read_string(api, &mut st),
            iter_read_string(api, &mut st),
        ) {
            pairs.push((k, v));
        }
        let _ = (api.message_iter_next)(&mut arr);
    }
    let _ = (api.message_iter_next)(it);
    pairs
}

pub unsafe fn append_u32(api: &DBusApi, it: &mut DBusMessageIter, v: u32) -> bool {
    (api.message_iter_append_basic)(it, DBUS_TYPE_UINT32, (&v as *const u32).cast()) != 0
}

pub unsafe fn append_i32(api: &DBusApi, it: &mut DBusMessageIter, v: i32) -> bool {
    (api.message_iter_append_basic)(it, DBUS_TYPE_INT32, (&v as *const i32).cast()) != 0
}

pub unsafe fn append_bool(api: &DBusApi, it: &mut DBusMessageIter, v: bool) -> bool {
    let b: u32 = u32::from(v);
    (api.message_iter_append_basic)(it, DBUS_TYPE_BOOLEAN, (&b as *const u32).cast()) != 0
}

pub unsafe fn append_string(api: &DBusApi, it: &mut DBusMessageIter, s: &str) -> bool {
    let Ok(cs) = CString::new(s) else {
        return false;
    };
    let ptr = cs.as_ptr();
    (api.message_iter_append_basic)(it, DBUS_TYPE_STRING, (&ptr as *const *const c_char).cast())
        != 0
}

pub unsafe fn append_object_path(api: &DBusApi, it: &mut DBusMessageIter, path: &str) -> bool {
    let Ok(cs) = CString::new(path) else {
        return false;
    };
    let ptr = cs.as_ptr();
    (api.message_iter_append_basic)(
        it,
        DBUS_TYPE_OBJECT_PATH,
        (&ptr as *const *const c_char).cast(),
    ) != 0
}

pub unsafe fn append_byte_array(api: &DBusApi, it: &mut DBusMessageIter, bytes: &[u8]) -> bool {
    let mut sub = new_iter();
    if (api.message_iter_open_container)(it, DBUS_TYPE_ARRAY, c"y".as_ptr(), &mut sub) == 0 {
        return false;
    }
    let ptr = bytes.as_ptr();
    let ok = (api.message_iter_append_fixed_array)(
        &mut sub,
        DBUS_TYPE_BYTE,
        (&ptr as *const *const u8).cast(),
        bytes.len() as c_int,
    ) != 0;
    let closed = (api.message_iter_close_container)(it, &mut sub) != 0;
    ok && closed
}

/// Appends an empty `a(si)` + `i32(0)` for Fcitx `UpdateFormattedPreedit`.
pub unsafe fn append_empty_preedit(api: &DBusApi, it: &mut DBusMessageIter) -> bool {
    let mut arr = new_iter();
    if (api.message_iter_open_container)(it, DBUS_TYPE_ARRAY, c"(si)".as_ptr(), &mut arr) == 0 {
        return false;
    }
    let closed = (api.message_iter_close_container)(it, &mut arr) != 0;
    closed && append_i32(api, it, 0)
}

/// Appends an IBus `IBusText` D-Bus variant `v<(sa{sv}sv)>`:
/// `("IBusText", {}, text, v<(sa{sv}av)>("IBusAttrList", {}, []))`.
pub unsafe fn append_ibus_text_variant(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    text: &str,
) -> bool {
    let mut outer_var = new_iter();
    if (api.message_iter_open_container)(
        it,
        DBUS_TYPE_VARIANT,
        c"(sa{sv}sv)".as_ptr(),
        &mut outer_var,
    ) == 0
    {
        return false;
    }
    let mut st = new_iter();
    let mut dict1 = new_iter();
    let mut attr_var = new_iter();
    let mut attr_st = new_iter();
    let mut dict2 = new_iter();
    let mut attrs = new_iter();
    (api.message_iter_open_container)(&mut outer_var, DBUS_TYPE_STRUCT, ptr::null(), &mut st) != 0
        && append_string(api, &mut st, "IBusText")
        && (api.message_iter_open_container)(&mut st, DBUS_TYPE_ARRAY, c"{sv}".as_ptr(), &mut dict1)
            != 0
        && (api.message_iter_close_container)(&mut st, &mut dict1) != 0
        && append_string(api, &mut st, text)
        && (api.message_iter_open_container)(
            &mut st,
            DBUS_TYPE_VARIANT,
            c"(sa{sv}av)".as_ptr(),
            &mut attr_var,
        ) != 0
        && (api.message_iter_open_container)(
            &mut attr_var,
            DBUS_TYPE_STRUCT,
            ptr::null(),
            &mut attr_st,
        ) != 0
        && append_string(api, &mut attr_st, "IBusAttrList")
        && (api.message_iter_open_container)(
            &mut attr_st,
            DBUS_TYPE_ARRAY,
            c"{sv}".as_ptr(),
            &mut dict2,
        ) != 0
        && (api.message_iter_close_container)(&mut attr_st, &mut dict2) != 0
        && (api.message_iter_open_container)(
            &mut attr_st,
            DBUS_TYPE_ARRAY,
            c"v".as_ptr(),
            &mut attrs,
        ) != 0
        && (api.message_iter_close_container)(&mut attr_st, &mut attrs) != 0
        && (api.message_iter_close_container)(&mut attr_var, &mut attr_st) != 0
        && (api.message_iter_close_container)(&mut st, &mut attr_var) != 0
        && (api.message_iter_close_container)(&mut outer_var, &mut st) != 0
        && (api.message_iter_close_container)(it, &mut outer_var) != 0
}

/// Appends an empty `a(uv)` (or optional single CommitString `(0, variant(s))`)
/// for Fcitx `ProcessKeyEventBatch`.
pub unsafe fn append_fcitx_batch_events(
    api: &DBusApi,
    it: &mut DBusMessageIter,
    commits: &[String],
) -> bool {
    let mut arr = new_iter();
    if (api.message_iter_open_container)(it, DBUS_TYPE_ARRAY, c"(uv)".as_ptr(), &mut arr) == 0 {
        return false;
    }
    for text in commits {
        let mut st = new_iter();
        if (api.message_iter_open_container)(&mut arr, DBUS_TYPE_STRUCT, ptr::null(), &mut st) == 0
        {
            return false;
        }
        let mut var = new_iter();
        let ok = append_u32(api, &mut st, 0)
            && (api.message_iter_open_container)(
                &mut st,
                DBUS_TYPE_VARIANT,
                c"s".as_ptr(),
                &mut var,
            ) != 0
            && append_string(api, &mut var, text)
            && (api.message_iter_close_container)(&mut st, &mut var) != 0
            && (api.message_iter_close_container)(&mut arr, &mut st) != 0;
        if !ok {
            return false;
        }
    }
    (api.message_iter_close_container)(it, &mut arr) != 0
}

/// Sends `msg` on `bus`, flushes, and unrefs `msg`.
pub unsafe fn send_and_unref(bus: &DBusBus, msg: *mut DBusMessage) -> bool {
    let Some(api) = dbus_api() else {
        return false;
    };
    if msg.is_null() || bus.conn.is_null() {
        return false;
    }
    let ok = (api.connection_send)(bus.conn, msg, ptr::null_mut()) != 0;
    (api.connection_flush)(bus.conn);
    (api.message_unref)(msg);
    ok
}

/// Sends an empty method return acknowledging `req`.
pub unsafe fn send_empty_reply(bus: &DBusBus, req: *mut DBusMessage) -> bool {
    let Some(api) = dbus_api() else {
        return false;
    };
    let rep = (api.message_new_method_return)(req);
    send_and_unref(bus, rep)
}

/// Sends a D-Bus error reply for an unknown method call.
pub unsafe fn send_unknown_method_error(
    bus: &DBusBus,
    req: *mut DBusMessage,
    detail: &str,
) -> bool {
    let Some(api) = dbus_api() else {
        return false;
    };
    let Ok(cdetail) = CString::new(detail) else {
        return false;
    };
    let rep = (api.message_new_error)(
        req,
        c"org.freedesktop.DBus.Error.UnknownMethod".as_ptr(),
        cdetail.as_ptr(),
    );
    send_and_unref(bus, rep)
}

/// Sends a single-string method return for `req` (e.g. `Introspect`).
pub unsafe fn send_string_reply(bus: &DBusBus, req: *mut DBusMessage, val: &str) -> bool {
    let Some(api) = dbus_api() else {
        return false;
    };
    let rep = (api.message_new_method_return)(req);
    if rep.is_null() {
        return false;
    }
    let mut it = new_iter();
    (api.message_iter_init_append)(rep, &mut it);
    let _ = append_string(api, &mut it, val);
    send_and_unref(bus, rep)
}

/// Allocates a targeted D-Bus signal message on `(path, iface, member)`.
pub unsafe fn new_targeted_signal(
    api: &DBusApi,
    path: &str,
    iface: &str,
    member: &str,
    dest: Option<&str>,
) -> *mut DBusMessage {
    let (Ok(cp), Ok(ci), Ok(cm)) = (
        CString::new(path),
        CString::new(iface),
        CString::new(member),
    ) else {
        return ptr::null_mut();
    };
    let sig = (api.message_new_signal)(cp.as_ptr(), ci.as_ptr(), cm.as_ptr());
    if !sig.is_null() {
        if let Some(d) = dest.and_then(|s| CString::new(s).ok()) {
            let _ = (api.message_set_destination)(sig, d.as_ptr());
        }
    }
    sig
}
