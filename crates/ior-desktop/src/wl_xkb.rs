//! `libxkbcommon` C-ABI bindings and pure XKB keymap / keysym resolution helpers.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

const XKB_KEY_NO_SYMBOL: u32 = 0;
const XKB_MOD_INVALID: u32 = u32::MAX;
const XKB_KEYMAP_FORMAT_TEXT_V1: u32 = 1;
const XKB_KEYSYM_CASE_INSENSITIVE: u32 = 1;

#[repr(C)]
pub struct XkbContext {
    _p: [u8; 0],
}

#[repr(C)]
pub struct XkbKeymap {
    _p: [u8; 0],
}

#[repr(C)]
struct XkbRuleNames {
    rules: *const c_char,
    model: *const c_char,
    layout: *const c_char,
    variant: *const c_char,
    options: *const c_char,
}

#[link(name = "xkbcommon")]
extern "C" {
    fn xkb_context_new(flags: u32) -> *mut XkbContext;
    fn xkb_context_unref(ctx: *mut XkbContext);
    fn xkb_keymap_new_from_names(
        ctx: *mut XkbContext,
        names: *const XkbRuleNames,
        flags: u32,
    ) -> *mut XkbKeymap;
    fn xkb_keymap_unref(km: *mut XkbKeymap);
    fn xkb_keymap_get_as_string(km: *mut XkbKeymap, format: u32) -> *mut c_char;
    fn xkb_keymap_mod_get_index(km: *mut XkbKeymap, name: *const c_char) -> u32;
    fn xkb_keymap_min_keycode(km: *mut XkbKeymap) -> u32;
    fn xkb_keymap_max_keycode(km: *mut XkbKeymap) -> u32;
    fn xkb_keymap_key_get_syms_by_level(
        km: *mut XkbKeymap,
        key: u32,
        layout: u32,
        level: u32,
        syms_out: *mut *const u32,
    ) -> c_int;
    fn xkb_keysym_from_name(name: *const c_char, flags: u32) -> u32;
    fn xkb_utf32_to_keysym(ucs: u32) -> u32;
}

extern "C" {
    fn free(p: *mut c_void);
}

pub struct XkbHandle {
    pub ctx: *mut XkbContext,
    pub keymap: *mut XkbKeymap,
    pub mod_shift: u32,
    pub mod_ctrl: u32,
    pub mod_alt: u32,
    pub mod_super: u32,
}

unsafe fn mod_bit(km: *mut XkbKeymap, name: &CStr) -> u32 {
    let idx = xkb_keymap_mod_get_index(km, name.as_ptr());
    if idx == XKB_MOD_INVALID {
        0
    } else {
        1u32 << idx
    }
}

pub fn open_us_keymap() -> Result<(XkbHandle, Vec<u8>), String> {
    unsafe {
        let ctx = xkb_context_new(0);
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
        let keymap = xkb_keymap_new_from_names(ctx, &names, 0);
        if keymap.is_null() {
            xkb_context_unref(ctx);
            return Err("xkb_keymap compilation failed".to_string());
        }
        let km_ptr = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
        if km_ptr.is_null() {
            xkb_keymap_unref(keymap);
            xkb_context_unref(ctx);
            return Err("xkb_keymap serialization failed".to_string());
        }
        let bytes = CStr::from_ptr(km_ptr).to_bytes_with_nul().to_vec();
        free(km_ptr.cast());
        let handle = XkbHandle {
            ctx,
            keymap,
            mod_shift: mod_bit(keymap, c"Shift"),
            mod_ctrl: mod_bit(keymap, c"Control"),
            mod_alt: mod_bit(keymap, c"Mod1"),
            mod_super: mod_bit(keymap, c"Mod4"),
        };
        Ok((handle, bytes))
    }
}

pub fn close_xkb(h: XkbHandle) {
    unsafe {
        if !h.keymap.is_null() {
            xkb_keymap_unref(h.keymap);
        }
        if !h.ctx.is_null() {
            xkb_context_unref(h.ctx);
        }
    }
}

pub fn utf32_to_keysym(ucs: u32) -> u32 {
    unsafe { xkb_utf32_to_keysym(ucs) }
}

pub fn resolve_named_keysym(raw: &str) -> u32 {
    match raw.to_ascii_lowercase().as_str() {
        "enter" | "return" => return 0xff0d,
        "esc" | "escape" => return 0xff1b,
        "tab" => return 0xff09,
        "backspace" | "bs" => return 0xff08,
        "del" | "delete" => return 0xffff,
        "space" => return 0x0020,
        "up" => return 0xff52,
        "down" => return 0xff54,
        "left" => return 0xff51,
        "right" => return 0xff53,
        "home" => return 0xff50,
        "end" => return 0xff57,
        "pageup" | "pgup" | "page_up" => return 0xff55,
        "pagedown" | "pgdn" | "page_down" => return 0xff56,
        "insert" | "ins" => return 0xff63,
        _ => {}
    }
    if raw.len() == 1 {
        return utf32_to_keysym(u32::from(raw.as_bytes()[0]));
    }
    CString::new(raw)
        .map(|cs| unsafe { xkb_keysym_from_name(cs.as_ptr(), XKB_KEYSYM_CASE_INSENSITIVE) })
        .unwrap_or(XKB_KEY_NO_SYMBOL)
}

pub fn lookup_keysym(h: &XkbHandle, target: u32) -> Option<(u32, bool)> {
    if target == XKB_KEY_NO_SYMBOL || h.keymap.is_null() {
        return None;
    }
    unsafe {
        let lo = xkb_keymap_min_keycode(h.keymap);
        let hi = xkb_keymap_max_keycode(h.keymap);
        for level in 0..2u32 {
            for kc in lo..=hi {
                if kc < 8 {
                    continue;
                }
                let mut syms: *const u32 = ptr::null();
                let n = xkb_keymap_key_get_syms_by_level(h.keymap, kc, 0, level, &mut syms);
                if n > 0 && !syms.is_null() {
                    let slice = std::slice::from_raw_parts(syms, n as usize);
                    if slice.contains(&target) {
                        return Some((kc - 8, level == 1));
                    }
                }
            }
        }
    }
    None
}

pub fn modifier_mask(h: &XkbHandle, raw: &str) -> u32 {
    match raw.to_ascii_lowercase().as_str() {
        "ctrl" | "control" | "ctrl_l" | "control_l" => h.mod_ctrl,
        "shift" | "shift_l" => h.mod_shift,
        "alt" | "mod1" | "alt_l" => h.mod_alt,
        "super" | "meta" | "win" | "logo" | "mod4" | "command" | "cmd" => h.mod_super,
        _ => 0,
    }
}
