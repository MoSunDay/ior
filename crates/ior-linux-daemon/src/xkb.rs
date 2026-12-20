//! Dynamic `libxkbcommon.so.0` keyboard keymap & modifier-state decoder.
//!
//! Parses Wayland compositor keymap fds (`mmap` read-only) or in-memory XKB
//! text keymaps, translates Linux evdev keycodes (`+ 8` XKB offset) into X11
//! keysyms, and maps active modifier indices to `voice::hotkey::MOD_*`.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::os::fd::RawFd;
use std::ptr;
use std::sync::OnceLock;

use voice::hotkey::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_SUPER};

const RTLD_LAZY: c_int = 1;
const XKB_KEYMAP_FORMAT_TEXT_V1: u32 = 1;
const XKB_MOD_INVALID: u32 = u32::MAX;
const XKB_STATE_MODS_EFFECTIVE: u32 = 1 << 3;
const PROT_READ: c_int = 1;
const MAP_PRIVATE: c_int = 2;

#[repr(C)]
struct XkbRuleNames {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

extern "C" {
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: c_int,
        flags: c_int,
        fd: c_int,
        offset: isize,
    ) -> *mut c_void;
    fn munmap(addr: *mut c_void, length: usize) -> c_int;
    fn free(p: *mut c_void);
}

type FnCtxNew = unsafe extern "C" fn(u32) -> *mut c_void;
type FnPtrVoid = unsafe extern "C" fn(*mut c_void);
type FnKmFromNames = unsafe extern "C" fn(*mut c_void, *const XkbRuleNames, u32) -> *mut c_void;
type FnKmFromBuf = unsafe extern "C" fn(*mut c_void, *const c_char, usize, u32, u32) -> *mut c_void;
type FnKmAsString = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_char;
type FnKmModIndex = unsafe extern "C" fn(*mut c_void, *const c_char) -> u32;
type FnKmKeyRepeats = unsafe extern "C" fn(*mut c_void, u32) -> c_int;
type FnStateNew = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnStateUpdateMask = unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, u32) -> u32;
type FnStateGetOneSym = unsafe extern "C" fn(*mut c_void, u32) -> u32;
type FnStateModIdxActive = unsafe extern "C" fn(*mut c_void, u32, u32) -> c_int;

struct XkbApi {
    ctx_new: FnCtxNew,
    ctx_unref: FnPtrVoid,
    km_from_names: FnKmFromNames,
    km_from_buf: FnKmFromBuf,
    km_unref: FnPtrVoid,
    km_as_string: FnKmAsString,
    km_mod_index: FnKmModIndex,
    km_key_repeats: FnKmKeyRepeats,
    state_new: FnStateNew,
    state_unref: FnPtrVoid,
    state_update_mask: FnStateUpdateMask,
    state_get_one_sym: FnStateGetOneSym,
    state_mod_idx_active: FnStateModIdxActive,
}

unsafe impl Send for XkbApi {}
unsafe impl Sync for XkbApi {}

unsafe fn load_sym<T: Copy>(h: *mut c_void, name: &CStr) -> Option<T> {
    let p = dlsym(h, name.as_ptr());
    (!p.is_null()).then(|| std::mem::transmute_copy(&p))
}

fn load_api_once() -> Option<XkbApi> {
    unsafe {
        let h = dlopen(c"libxkbcommon.so.0".as_ptr(), RTLD_LAZY);
        if h.is_null() {
            return None;
        }
        Some(XkbApi {
            ctx_new: load_sym(h, c"xkb_context_new")?,
            ctx_unref: load_sym(h, c"xkb_context_unref")?,
            km_from_names: load_sym(h, c"xkb_keymap_new_from_names")?,
            km_from_buf: load_sym(h, c"xkb_keymap_new_from_buffer")?,
            km_unref: load_sym(h, c"xkb_keymap_unref")?,
            km_as_string: load_sym(h, c"xkb_keymap_get_as_string")?,
            km_mod_index: load_sym(h, c"xkb_keymap_mod_get_index")?,
            km_key_repeats: load_sym(h, c"xkb_keymap_key_repeats")?,
            state_new: load_sym(h, c"xkb_state_new")?,
            state_unref: load_sym(h, c"xkb_state_unref")?,
            state_update_mask: load_sym(h, c"xkb_state_update_mask")?,
            state_get_one_sym: load_sym(h, c"xkb_state_key_get_one_sym")?,
            state_mod_idx_active: load_sym(h, c"xkb_state_mod_index_is_active")?,
        })
    }
}

fn api() -> Result<&'static XkbApi, String> {
    static API: OnceLock<Option<XkbApi>> = OnceLock::new();
    API.get_or_init(load_api_once)
        .as_ref()
        .ok_or_else(|| "libxkbcommon.so.0 unavailable".to_string())
}

/// Owned XKB context, keymap, state, and cached modifier indices.
pub struct XkbRuntime {
    ctx: *mut c_void,
    keymap: *mut c_void,
    state: *mut c_void,
    idx_shift: u32,
    idx_ctrl: u32,
    idx_alt: u32,
    idx_super: u32,
    keymap_bytes: Vec<u8>,
}

impl Drop for XkbRuntime {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            unsafe {
                if !self.state.is_null() {
                    (a.state_unref)(self.state);
                }
                if !self.keymap.is_null() {
                    (a.km_unref)(self.keymap);
                }
                if !self.ctx.is_null() {
                    (a.ctx_unref)(self.ctx);
                }
            }
        }
    }
}

/// Initializes a default US XKB runtime (safe fallback before compositor keymap).
pub fn new_us_xkb() -> Result<XkbRuntime, String> {
    let a = api()?;
    unsafe {
        let ctx = (a.ctx_new)(0);
        if ctx.is_null() {
            return Err("xkb_context_new failed".to_string());
        }
        let names = XkbRuleNames {
            rules: ptr::null(),
            model: ptr::null(),
            layout: c"us".as_ptr(),
            variant: ptr::null(),
            options: ptr::null(),
        };
        let km = (a.km_from_names)(ctx, &names, 0);
        if km.is_null() {
            (a.ctx_unref)(ctx);
            return Err("xkb_keymap_new_from_names(us) failed".to_string());
        }
        let st = (a.state_new)(km);
        if st.is_null() {
            (a.km_unref)(km);
            (a.ctx_unref)(ctx);
            return Err("xkb_state_new failed".to_string());
        }
        let raw_str = (a.km_as_string)(km, XKB_KEYMAP_FORMAT_TEXT_V1);
        let bytes = if raw_str.is_null() {
            Vec::new()
        } else {
            let v = CStr::from_ptr(raw_str).to_bytes_with_nul().to_vec();
            free(raw_str.cast());
            v
        };
        Ok(build_runtime(a, ctx, km, st, bytes))
    }
}

/// Replaces keymap from raw UTF-8 XKB keymap buffer (with or without trailing NUL).
pub fn load_keymap_from_bytes(rt: &mut XkbRuntime, raw: &[u8]) -> Result<(), String> {
    let a = api()?;
    let trimmed = raw
        .iter()
        .position(|&b| b == 0)
        .map_or(raw, |nul| &raw[..nul]);
    if trimmed.is_empty() {
        return Err("empty XKB keymap buffer".to_string());
    }
    unsafe {
        let km = (a.km_from_buf)(
            rt.ctx,
            trimmed.as_ptr().cast::<c_char>(),
            trimmed.len(),
            XKB_KEYMAP_FORMAT_TEXT_V1,
            0,
        );
        if km.is_null() {
            return Err("xkb_keymap_new_from_buffer failed".to_string());
        }
        let st = (a.state_new)(km);
        if st.is_null() {
            (a.km_unref)(km);
            return Err("xkb_state_new failed".to_string());
        }
        if !rt.state.is_null() {
            (a.state_unref)(rt.state);
        }
        if !rt.keymap.is_null() {
            (a.km_unref)(rt.keymap);
        }
        let mut owned = trimmed.to_vec();
        owned.push(0);
        rt.keymap = km;
        rt.state = st;
        rt.idx_shift = (a.km_mod_index)(km, c"Shift".as_ptr());
        rt.idx_ctrl = (a.km_mod_index)(km, c"Control".as_ptr());
        rt.idx_alt = (a.km_mod_index)(km, c"Mod1".as_ptr());
        rt.idx_super = (a.km_mod_index)(km, c"Mod4".as_ptr());
        rt.keymap_bytes = owned;
    }
    Ok(())
}

/// Maps a compositor-supplied keymap `fd` (`size` bytes) and loads it into `rt`.
/// Caller remains responsible for closing `fd`.
pub fn load_keymap_from_fd(rt: &mut XkbRuntime, fd: RawFd, size: u32) -> Result<(), String> {
    if fd < 0 || size == 0 {
        return Err("invalid keymap fd or zero size".to_string());
    }
    let len = size as usize;
    unsafe {
        let ptr = mmap(ptr::null_mut(), len, PROT_READ, MAP_PRIVATE, fd, 0);
        if ptr == (-1isize as *mut c_void) || ptr.is_null() {
            return Err("mmap failed on compositor keymap fd".to_string());
        }
        let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), len);
        let res = load_keymap_from_bytes(rt, slice);
        let _ = munmap(ptr, len);
        res
    }
}

/// Applies compositor modifier mask updates to `rt`'s XKB state.
pub fn update_mask(rt: &mut XkbRuntime, depressed: u32, latched: u32, locked: u32, group: u32) {
    if let Ok(a) = api() {
        if !rt.state.is_null() {
            unsafe {
                let _ = (a.state_update_mask)(rt.state, depressed, latched, locked, 0, 0, group);
            }
        }
    }
}

/// Translates Linux evdev `keycode` (`+8` XKB offset) to `(keysym, ior_mods)`.
pub fn key_to_sym_and_mods(rt: &XkbRuntime, evdev_keycode: u32) -> (u32, u32) {
    let Ok(a) = api() else {
        return (0, 0);
    };
    if rt.state.is_null() {
        return (0, 0);
    }
    let xkb_code = evdev_keycode.saturating_add(8);
    let sym = unsafe { (a.state_get_one_sym)(rt.state, xkb_code) };
    let mods = active_ior_mods(a, rt);
    (sym, mods)
}

/// True when `evdev_keycode` should auto-repeat according to the loaded keymap.
pub fn key_repeats(rt: &XkbRuntime, evdev_keycode: u32) -> bool {
    let Ok(a) = api() else {
        return false;
    };
    if rt.keymap.is_null() {
        return false;
    }
    unsafe { (a.km_key_repeats)(rt.keymap, evdev_keycode.saturating_add(8)) != 0 }
}

/// Returns NUL-terminated XKB text keymap bytes (for `zwp_virtual_keyboard_v1`).
pub fn keymap_bytes(rt: &XkbRuntime) -> &[u8] {
    &rt.keymap_bytes
}

/// Returns bitmask of XKB modifier bit for `Shift`/`Control`/`Mod1`/`Mod4`.
pub fn xkb_mod_bit(rt: &XkbRuntime, ior_mod: u32) -> u32 {
    let idx = match ior_mod {
        MOD_SHIFT => rt.idx_shift,
        MOD_CTRL => rt.idx_ctrl,
        MOD_ALT => rt.idx_alt,
        MOD_SUPER => rt.idx_super,
        _ => XKB_MOD_INVALID,
    };
    if idx == XKB_MOD_INVALID || idx >= 32 {
        0
    } else {
        1u32 << idx
    }
}

fn active_ior_mods(a: &XkbApi, rt: &XkbRuntime) -> u32 {
    let mut mods = 0u32;
    let check = |idx: u32| -> bool {
        idx != XKB_MOD_INVALID
            && unsafe { (a.state_mod_idx_active)(rt.state, idx, XKB_STATE_MODS_EFFECTIVE) > 0 }
    };
    if check(rt.idx_shift) {
        mods |= MOD_SHIFT;
    }
    if check(rt.idx_ctrl) {
        mods |= MOD_CTRL;
    }
    if check(rt.idx_alt) {
        mods |= MOD_ALT;
    }
    if check(rt.idx_super) {
        mods |= MOD_SUPER;
    }
    mods
}

unsafe fn build_runtime(
    a: &XkbApi,
    ctx: *mut c_void,
    km: *mut c_void,
    st: *mut c_void,
    bytes: Vec<u8>,
) -> XkbRuntime {
    XkbRuntime {
        ctx,
        keymap: km,
        state: st,
        idx_shift: (a.km_mod_index)(km, c"Shift".as_ptr()),
        idx_ctrl: (a.km_mod_index)(km, c"Control".as_ptr()),
        idx_alt: (a.km_mod_index)(km, c"Mod1".as_ptr()),
        idx_super: (a.km_mod_index)(km, c"Mod4".as_ptr()),
        keymap_bytes: bytes,
    }
}
