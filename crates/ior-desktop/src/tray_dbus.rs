//! Native Linux `org.kde.StatusNotifierWatcher` / `org.kde.StatusNotifierItem`
//! system-tray discovery and activation over session DBus via
//! `dlopen("libgio-2.0.so.0")` (zero Python, zero subprocesses, ~2 ms).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;
const G_BUS_TYPE_SESSION: c_int = 2;
const G_DBUS_CALL_FLAGS_NONE: c_int = 0;
const DBUS_TIMEOUT_MS: c_int = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayItem {
    pub service: String,
    pub object_path: String,
    pub id: String,
    pub title: String,
    pub tooltip: String,
    pub status: String,
}

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type FnBusGetSync = unsafe extern "C" fn(c_int, *mut c_void, *mut *mut c_void) -> *mut c_void;
type FnDbusCallSync = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_void,
    *const c_void,
    c_int,
    c_int,
    *mut c_void,
    *mut *mut c_void,
) -> *mut c_void;
type FnVarNew = unsafe extern "C" fn(*const c_char, ...) -> *mut c_void;
type FnVarChild = unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void;
type FnVarNChildren = unsafe extern "C" fn(*mut c_void) -> usize;
type FnVarGetVar = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnVarGetStr = unsafe extern "C" fn(*mut c_void, *mut usize) -> *const c_char;
type FnVarIsType = unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int;
type FnVoidPtr = unsafe extern "C" fn(*mut c_void);

struct GioDbusApi {
    bus_get_sync: FnBusGetSync,
    call_sync: FnDbusCallSync,
    var_new: FnVarNew,
    var_child: FnVarChild,
    var_n_children: FnVarNChildren,
    var_get_variant: FnVarGetVar,
    var_get_string: FnVarGetStr,
    var_is_of_type: FnVarIsType,
    var_unref: FnVoidPtr,
    obj_unref: FnVoidPtr,
    err_free: FnVoidPtr,
}

unsafe impl Send for GioDbusApi {}
unsafe impl Sync for GioDbusApi {}

unsafe fn load_sym<T: Copy>(h: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(h, name.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

fn load_api_once() -> Option<GioDbusApi> {
    unsafe {
        let h_gio = dlopen(c"libgio-2.0.so.0".as_ptr(), RTLD_LAZY);
        let h_glib = dlopen(c"libglib-2.0.so.0".as_ptr(), RTLD_LAZY);
        let h_gobj = dlopen(c"libgobject-2.0.so.0".as_ptr(), RTLD_LAZY);
        if h_gio.is_null() || h_glib.is_null() || h_gobj.is_null() {
            return None;
        }
        Some(GioDbusApi {
            bus_get_sync: load_sym(h_gio, c"g_bus_get_sync")?,
            call_sync: load_sym(h_gio, c"g_dbus_connection_call_sync")?,
            var_new: load_sym(h_glib, c"g_variant_new")?,
            var_child: load_sym(h_glib, c"g_variant_get_child_value")?,
            var_n_children: load_sym(h_glib, c"g_variant_n_children")?,
            var_get_variant: load_sym(h_glib, c"g_variant_get_variant")?,
            var_get_string: load_sym(h_glib, c"g_variant_get_string")?,
            var_is_of_type: load_sym(h_glib, c"g_variant_is_of_type")?,
            var_unref: load_sym(h_glib, c"g_variant_unref")?,
            obj_unref: load_sym(h_gobj, c"g_object_unref")?,
            err_free: load_sym(h_glib, c"g_error_free")?,
        })
    }
}

fn api() -> Option<&'static GioDbusApi> {
    static API: OnceLock<Option<GioDbusApi>> = OnceLock::new();
    API.get_or_init(load_api_once).as_ref()
}

unsafe fn clear_err(a: &GioDbusApi, err: &mut *mut c_void) {
    if !(*err).is_null() {
        (a.err_free)(*err);
        *err = ptr::null_mut();
    }
}

unsafe fn var_as_string(a: &GioDbusApi, v: *mut c_void) -> String {
    if v.is_null() || (a.var_is_of_type)(v, c"s".as_ptr()) == 0 {
        return String::new();
    }
    let p = (a.var_get_string)(v, ptr::null_mut());
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

unsafe fn get_dbus_prop(
    a: &GioDbusApi,
    conn: *mut c_void,
    dest: &CStr,
    path: &CStr,
    iface: &CStr,
    prop: &CStr,
) -> *mut c_void {
    let params = (a.var_new)(c"(ss)".as_ptr(), iface.as_ptr(), prop.as_ptr());
    let mut err: *mut c_void = ptr::null_mut();
    let reply = (a.call_sync)(
        conn,
        dest.as_ptr(),
        path.as_ptr(),
        c"org.freedesktop.DBus.Properties".as_ptr(),
        c"Get".as_ptr(),
        params,
        ptr::null(),
        G_DBUS_CALL_FLAGS_NONE,
        DBUS_TIMEOUT_MS,
        ptr::null_mut(),
        &mut err,
    );
    clear_err(a, &mut err);
    if reply.is_null() {
        return ptr::null_mut();
    }
    let inner = if (a.var_n_children)(reply) > 0 {
        let boxed = (a.var_child)(reply, 0);
        let unboxed = if !boxed.is_null() && (a.var_is_of_type)(boxed, c"v".as_ptr()) != 0 {
            (a.var_get_variant)(boxed)
        } else {
            ptr::null_mut()
        };
        if !boxed.is_null() {
            (a.var_unref)(boxed);
        }
        unboxed
    } else {
        ptr::null_mut()
    };
    (a.var_unref)(reply);
    inner
}

unsafe fn get_prop_str(
    a: &GioDbusApi,
    conn: *mut c_void,
    dest: &CStr,
    path: &CStr,
    iface: &CStr,
    prop: &CStr,
) -> String {
    let v = get_dbus_prop(a, conn, dest, path, iface, prop);
    if v.is_null() {
        return String::new();
    }
    let s = var_as_string(a, v);
    (a.var_unref)(v);
    s
}

unsafe fn get_tooltip_text(
    a: &GioDbusApi,
    conn: *mut c_void,
    dest: &CStr,
    path: &CStr,
    iface: &CStr,
) -> String {
    let v = get_dbus_prop(a, conn, dest, path, iface, c"ToolTip");
    if v.is_null() {
        return String::new();
    }
    let mut out = String::new();
    if (a.var_n_children)(v) >= 3 {
        let title_v = (a.var_child)(v, 2);
        out = var_as_string(a, title_v);
        if !title_v.is_null() {
            (a.var_unref)(title_v);
        }
    }
    (a.var_unref)(v);
    out
}

pub fn parse_sni_entry(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if let Some(idx) = trimmed.find('/') {
        (trimmed[..idx].to_string(), trimmed[idx..].to_string())
    } else {
        (trimmed.to_string(), "/StatusNotifierItem".to_string())
    }
}

pub fn query_tray_items() -> Vec<TrayItem> {
    let Some(a) = api() else {
        return Vec::new();
    };
    unsafe {
        let mut err: *mut c_void = ptr::null_mut();
        let conn = (a.bus_get_sync)(G_BUS_TYPE_SESSION, ptr::null_mut(), &mut err);
        clear_err(a, &mut err);
        if conn.is_null() {
            return Vec::new();
        }
        let mut raw_entries = Vec::new();
        for watcher in [
            c"org.kde.StatusNotifierWatcher",
            c"org.freedesktop.StatusNotifierWatcher",
        ] {
            let arr = get_dbus_prop(
                a,
                conn,
                watcher,
                c"/StatusNotifierWatcher",
                watcher,
                c"RegisteredStatusNotifierItems",
            );
            if !arr.is_null() {
                let n = (a.var_n_children)(arr);
                for i in 0..n {
                    let ch = (a.var_child)(arr, i);
                    let s = var_as_string(a, ch);
                    if !ch.is_null() {
                        (a.var_unref)(ch);
                    }
                    if !s.is_empty() && !raw_entries.contains(&s) {
                        raw_entries.push(s);
                    }
                }
                (a.var_unref)(arr);
                if !raw_entries.is_empty() {
                    break;
                }
            }
        }
        let mut items = Vec::new();
        for entry in raw_entries {
            let (service, object_path) = parse_sni_entry(&entry);
            let (Ok(cs_dest), Ok(cs_path)) = (
                CString::new(service.as_str()),
                CString::new(object_path.as_str()),
            ) else {
                continue;
            };
            let iface = c"org.kde.StatusNotifierItem";
            let id = get_prop_str(a, conn, &cs_dest, &cs_path, iface, c"Id");
            let title = get_prop_str(a, conn, &cs_dest, &cs_path, iface, c"Title");
            let status = get_prop_str(a, conn, &cs_dest, &cs_path, iface, c"Status");
            let tooltip = get_tooltip_text(a, conn, &cs_dest, &cs_path, iface);
            items.push(TrayItem {
                service,
                object_path,
                id,
                title,
                tooltip,
                status,
            });
        }
        (a.obj_unref)(conn);
        items
    }
}

pub fn activate_tray_item(item: &TrayItem) -> Result<(), String> {
    let a = api().ok_or("libgio-2.0.so.0 unavailable")?;
    let cs_dest = CString::new(item.service.as_str()).map_err(|_| "invalid tray service")?;
    let cs_path = CString::new(item.object_path.as_str()).map_err(|_| "invalid tray path")?;
    unsafe {
        let mut err: *mut c_void = ptr::null_mut();
        let conn = (a.bus_get_sync)(G_BUS_TYPE_SESSION, ptr::null_mut(), &mut err);
        clear_err(a, &mut err);
        if conn.is_null() {
            return Err("session DBus unavailable".to_string());
        }
        let params = (a.var_new)(c"(ii)".as_ptr(), 0 as c_int, 0 as c_int);
        let reply = (a.call_sync)(
            conn,
            cs_dest.as_ptr(),
            cs_path.as_ptr(),
            c"org.kde.StatusNotifierItem".as_ptr(),
            c"Activate".as_ptr(),
            params,
            ptr::null(),
            G_DBUS_CALL_FLAGS_NONE,
            1500,
            ptr::null_mut(),
            &mut err,
        );
        let ok = err.is_null();
        clear_err(a, &mut err);
        if !reply.is_null() {
            (a.var_unref)(reply);
        }
        (a.obj_unref)(conn);
        if ok {
            Ok(())
        } else {
            Err(format!(
                "StatusNotifierItem.Activate failed on {}",
                item.service
            ))
        }
    }
}
