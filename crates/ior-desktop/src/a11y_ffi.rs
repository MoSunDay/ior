//! Native Linux AT-SPI2 C-ABI bindings loaded dynamically via `dlopen("libatspi.so.0")`
//! so the binary has zero Python dependency and builds without `libatspi2.0-dev`.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 1;
const ATSPI_COORD_TYPE_SCREEN: c_int = 0;

/// Verified `AtspiStateType` integer ordinals from `libatspi.so.0`.
const TRACKED_STATES: &[(&str, c_int)] = &[
    ("active", 1),
    ("checked", 4),
    ("editable", 7),
    ("focusable", 11),
    ("focused", 12),
    ("sensitive", 24),
    ("showing", 25),
    ("visible", 30),
];

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AtspiRect {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
}

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

type FnInit = unsafe extern "C" fn() -> c_int;
type FnGetDesktop = unsafe extern "C" fn(c_int) -> *mut c_void;
type FnChildCount = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;
type FnChildAt = unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_void;
type FnGetStr = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_char;
type FnGetStateSet = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnStateContains = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnGetIface = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnNActions = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;
type FnActionName = unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_char;
type FnDoAction = unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> c_int;
type FnGetExtents = unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut AtspiRect;
type FnSetText = unsafe extern "C" fn(*mut c_void, *const c_char, *mut *mut c_void) -> c_int;
type FnVoidPtr = unsafe extern "C" fn(*mut c_void);

pub struct AtspiApi {
    get_desktop: FnGetDesktop,
    child_count: FnChildCount,
    child_at: FnChildAt,
    get_name: FnGetStr,
    get_description: FnGetStr,
    get_role_name: FnGetStr,
    get_state_set: FnGetStateSet,
    state_contains: FnStateContains,
    get_action_iface: FnGetIface,
    get_n_actions: FnNActions,
    get_action_name: FnActionName,
    do_action: FnDoAction,
    get_component_iface: FnGetIface,
    get_extents: FnGetExtents,
    get_editable_text_iface: FnGetIface,
    set_text_contents: FnSetText,
    g_object_unref: FnVoidPtr,
    g_free: FnVoidPtr,
    g_error_free: FnVoidPtr,
}

unsafe impl Send for AtspiApi {}
unsafe impl Sync for AtspiApi {}

unsafe fn load_sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(handle, name.as_ptr());
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&p))
    }
}

fn load_api_once() -> Option<AtspiApi> {
    unsafe {
        let h_atspi = dlopen(c"libatspi.so.0".as_ptr(), RTLD_LAZY);
        let h_gobj = dlopen(c"libgobject-2.0.so.0".as_ptr(), RTLD_LAZY);
        let h_glib = dlopen(c"libglib-2.0.so.0".as_ptr(), RTLD_LAZY);
        if h_atspi.is_null() || h_gobj.is_null() || h_glib.is_null() {
            return None;
        }
        let init: FnInit = load_sym(h_atspi, c"atspi_init")?;
        let rc = init();
        if rc != 0 && rc != 1 {
            return None;
        }
        Some(AtspiApi {
            get_desktop: load_sym(h_atspi, c"atspi_get_desktop")?,
            child_count: load_sym(h_atspi, c"atspi_accessible_get_child_count")?,
            child_at: load_sym(h_atspi, c"atspi_accessible_get_child_at_index")?,
            get_name: load_sym(h_atspi, c"atspi_accessible_get_name")?,
            get_description: load_sym(h_atspi, c"atspi_accessible_get_description")?,
            get_role_name: load_sym(h_atspi, c"atspi_accessible_get_role_name")?,
            get_state_set: load_sym(h_atspi, c"atspi_accessible_get_state_set")?,
            state_contains: load_sym(h_atspi, c"atspi_state_set_contains")?,
            get_action_iface: load_sym(h_atspi, c"atspi_accessible_get_action_iface")?,
            get_n_actions: load_sym(h_atspi, c"atspi_action_get_n_actions")?,
            get_action_name: load_sym(h_atspi, c"atspi_action_get_action_name")?,
            do_action: load_sym(h_atspi, c"atspi_action_do_action")?,
            get_component_iface: load_sym(h_atspi, c"atspi_accessible_get_component_iface")?,
            get_extents: load_sym(h_atspi, c"atspi_component_get_extents")?,
            get_editable_text_iface: load_sym(
                h_atspi,
                c"atspi_accessible_get_editable_text_iface",
            )?,
            set_text_contents: load_sym(h_atspi, c"atspi_editable_text_set_text_contents")?,
            g_object_unref: load_sym(h_gobj, c"g_object_unref")?,
            g_free: load_sym(h_glib, c"g_free")?,
            g_error_free: load_sym(h_glib, c"g_error_free")?,
        })
    }
}

pub fn api() -> Option<&'static AtspiApi> {
    static API: OnceLock<Option<AtspiApi>> = OnceLock::new();
    API.get_or_init(load_api_once).as_ref()
}

pub fn is_atspi_available() -> bool {
    api().is_some()
}

unsafe fn clear_gerr(api: &AtspiApi, err: &mut *mut c_void) {
    if !(*err).is_null() {
        (api.g_error_free)(*err);
        *err = ptr::null_mut();
    }
}

unsafe fn take_gstr(api: &AtspiApi, p: *mut c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    (api.g_free)(p.cast());
    s
}

pub(crate) fn unref_obj(api: &AtspiApi, obj: *mut c_void) {
    if !obj.is_null() {
        unsafe { (api.g_object_unref)(obj) };
    }
}

pub(crate) fn get_desktop(api: &AtspiApi) -> *mut c_void {
    unsafe { (api.get_desktop)(0) }
}

pub(crate) fn child_count(api: &AtspiApi, obj: *mut c_void) -> i32 {
    if obj.is_null() {
        return 0;
    }
    let mut err: *mut c_void = ptr::null_mut();
    let n = unsafe { (api.child_count)(obj, &mut err) };
    unsafe { clear_gerr(api, &mut err) };
    n.max(0)
}

pub(crate) fn child_at(api: &AtspiApi, obj: *mut c_void, idx: i32) -> *mut c_void {
    if obj.is_null() || idx < 0 {
        return ptr::null_mut();
    }
    let mut err: *mut c_void = ptr::null_mut();
    let ch = unsafe { (api.child_at)(obj, idx, &mut err) };
    unsafe { clear_gerr(api, &mut err) };
    ch
}

pub(crate) fn node_name(api: &AtspiApi, obj: *mut c_void) -> String {
    let mut err: *mut c_void = ptr::null_mut();
    let p = unsafe { (api.get_name)(obj, &mut err) };
    unsafe {
        clear_gerr(api, &mut err);
        take_gstr(api, p)
    }
}

pub(crate) fn node_description(api: &AtspiApi, obj: *mut c_void) -> String {
    let mut err: *mut c_void = ptr::null_mut();
    let p = unsafe { (api.get_description)(obj, &mut err) };
    unsafe {
        clear_gerr(api, &mut err);
        take_gstr(api, p)
    }
}

pub(crate) fn node_role_name(api: &AtspiApi, obj: *mut c_void) -> String {
    let mut err: *mut c_void = ptr::null_mut();
    let p = unsafe { (api.get_role_name)(obj, &mut err) };
    unsafe {
        clear_gerr(api, &mut err);
        take_gstr(api, p)
    }
}

pub(crate) fn node_states(api: &AtspiApi, obj: *mut c_void) -> Vec<String> {
    let ss = unsafe { (api.get_state_set)(obj) };
    if ss.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for &(name, code) in TRACKED_STATES {
        if unsafe { (api.state_contains)(ss, code) } != 0 {
            out.push(name.to_string());
        }
    }
    unref_obj(api, ss);
    out
}

pub(crate) fn node_actions(api: &AtspiApi, obj: *mut c_void) -> Vec<String> {
    let ai = unsafe { (api.get_action_iface)(obj) };
    if ai.is_null() {
        return Vec::new();
    }
    let mut err: *mut c_void = ptr::null_mut();
    let n = unsafe { (api.get_n_actions)(ai, &mut err) }.clamp(0, 8);
    unsafe { clear_gerr(api, &mut err) };
    let mut out = Vec::new();
    for idx in 0..n {
        let p = unsafe { (api.get_action_name)(ai, idx, &mut err) };
        unsafe { clear_gerr(api, &mut err) };
        let nm = unsafe { take_gstr(api, p) };
        if !nm.is_empty() {
            out.push(nm);
        }
    }
    unref_obj(api, ai);
    out
}

pub(crate) fn node_extents(api: &AtspiApi, obj: *mut c_void) -> [i32; 4] {
    let ci = unsafe { (api.get_component_iface)(obj) };
    if ci.is_null() {
        return [0, 0, 0, 0];
    }
    let mut err: *mut c_void = ptr::null_mut();
    let rect_ptr = unsafe { (api.get_extents)(ci, ATSPI_COORD_TYPE_SCREEN, &mut err) };
    unsafe { clear_gerr(api, &mut err) };
    unref_obj(api, ci);
    if rect_ptr.is_null() {
        return [0, 0, 0, 0];
    }
    let r = unsafe { *rect_ptr };
    unsafe { (api.g_free)(rect_ptr.cast()) };
    [r.x, r.y, r.width, r.height]
}

pub(crate) fn node_do_action(
    api: &AtspiApi,
    obj: *mut c_void,
    wanted: Option<&str>,
) -> Result<String, String> {
    let ai = unsafe { (api.get_action_iface)(obj) };
    if ai.is_null() {
        return Err("element exposes no AT-SPI action interface".to_string());
    }
    let mut err: *mut c_void = ptr::null_mut();
    let n = unsafe { (api.get_n_actions)(ai, &mut err) };
    unsafe { clear_gerr(api, &mut err) };
    if n <= 0 {
        unref_obj(api, ai);
        return Err("element exposes zero AT-SPI actions".to_string());
    }
    let mut chosen = 0;
    let first_p = unsafe { (api.get_action_name)(ai, 0, &mut err) };
    unsafe { clear_gerr(api, &mut err) };
    let mut chosen_name = unsafe { take_gstr(api, first_p) };
    if chosen_name.is_empty() {
        chosen_name = "action0".to_string();
    }
    if let Some(w) = wanted
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        for idx in 0..n {
            let p = unsafe { (api.get_action_name)(ai, idx, &mut err) };
            unsafe { clear_gerr(api, &mut err) };
            let nm = unsafe { take_gstr(api, p) };
            if nm.to_ascii_lowercase() == w {
                chosen = idx;
                chosen_name = nm;
                break;
            }
        }
    }
    let ok = unsafe { (api.do_action)(ai, chosen, &mut err) } != 0;
    unsafe { clear_gerr(api, &mut err) };
    unref_obj(api, ai);
    if ok {
        Ok(chosen_name)
    } else {
        Err(format!("AT-SPI do_action('{chosen_name}') returned false"))
    }
}

pub(crate) fn node_set_text(api: &AtspiApi, obj: *mut c_void, text: &str) -> Result<(), String> {
    let ed = unsafe { (api.get_editable_text_iface)(obj) };
    if ed.is_null() {
        return Err("element is not editable".to_string());
    }
    let cs = CString::new(text).map_err(|_| "text contains NUL byte".to_string())?;
    let mut err: *mut c_void = ptr::null_mut();
    let ok = unsafe { (api.set_text_contents)(ed, cs.as_ptr(), &mut err) } != 0;
    unsafe { clear_gerr(api, &mut err) };
    unref_obj(api, ed);
    if ok {
        Ok(())
    } else {
        Err("AT-SPI set_text_contents returned false".to_string())
    }
}
