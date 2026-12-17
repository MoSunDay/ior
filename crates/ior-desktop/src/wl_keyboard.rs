//! Native Rust Wayland virtual keyboard (`zwp_virtual_keyboard_manager_v1`)
//! persistent session primitives (`send_combo`, `key_down`, `key_up`,
//! `set_clipboard`, `type_text`).

use std::ffi::{c_char, c_void};
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::ptr;

use crate::input_parse::{is_pure_printable_ascii, is_terminal_app_id, KeyCombo, TypeMode};
use crate::wl_display::{connect_display, cstr_to_string};
use crate::wl_ffi::{
    self, WlDisplay, WlProxy, WlRegistryListener, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
    WL_KEYBOARD_KEY_STATE_PRESSED, WL_KEYBOARD_KEY_STATE_RELEASED,
    ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE, ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE,
};
use crate::wl_pointer::{now_ms, sleep_ms};
use crate::wl_windows::active_app_id;
use crate::wl_xkb::{
    close_xkb, lookup_keysym, modifier_mask, open_us_keymap, resolve_named_keysym, utf32_to_keysym,
    XkbHandle,
};

pub struct VirtualKeyboard {
    display: *mut WlDisplay,
    registry: *mut WlProxy,
    seat: *mut WlProxy,
    vkbd_mgr: *mut WlProxy,
    vkbd: *mut WlProxy,
    xkb: Option<XkbHandle>,
    depressed_mods: u32,
    held_evdev_keys: Vec<u32>,
}

unsafe fn vkbd_key(vkbd: *mut WlProxy, evdev: u32, state: u32) {
    let ver = wl_ffi::wl_proxy_get_version(vkbd);
    wl_ffi::wl_proxy_marshal_flags(vkbd, 1, ptr::null(), ver, 0, now_ms(), evdev, state);
}

unsafe fn vkbd_mods(vkbd: *mut WlProxy, depressed: u32) {
    let ver = wl_ffi::wl_proxy_get_version(vkbd);
    wl_ffi::wl_proxy_marshal_flags(vkbd, 2, ptr::null(), ver, 0, depressed, 0u32, 0u32, 0u32);
}

extern "C" fn on_kbd_global(
    data: *mut c_void,
    reg: *mut WlProxy,
    name: u32,
    iface: *const c_char,
    _: u32,
) {
    if data.is_null() || iface.is_null() {
        return;
    }
    let s = unsafe { &mut *(data as *mut VirtualKeyboard) };
    let nm = cstr_to_string(iface);
    unsafe {
        if nm == "wl_seat" && s.seat.is_null() {
            s.seat = wl_ffi::registry_bind(reg, name, &wl_ffi::wl_seat_interface, 1);
        } else if nm == "zwp_virtual_keyboard_manager_v1" && s.vkbd_mgr.is_null() {
            s.vkbd_mgr =
                wl_ffi::registry_bind(reg, name, &ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE, 1);
        }
    }
}

extern "C" fn on_kbd_remove(_: *mut c_void, _: *mut WlProxy, _: u32) {}

static KBD_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_kbd_global,
    global_remove: on_kbd_remove,
};

fn create_unlinked_keymap_file(bytes: &[u8]) -> std::io::Result<fs::File> {
    let path = std::env::temp_dir().join(format!(
        "ior-desktop-xkb-{}-{}.tmp",
        std::process::id(),
        now_ms()
    ));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    let _ = fs::remove_file(&path);
    file.write_all(bytes)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

pub fn open_keyboard() -> Result<Box<VirtualKeyboard>, String> {
    let display = unsafe { connect_display() };
    if display.is_null() {
        return Err("Wayland display unavailable".to_string());
    }
    let mut s = Box::new(VirtualKeyboard {
        display,
        registry: ptr::null_mut(),
        seat: ptr::null_mut(),
        vkbd_mgr: ptr::null_mut(),
        vkbd: ptr::null_mut(),
        xkb: None,
        depressed_mods: 0,
        held_evdev_keys: Vec::new(),
    });
    let s_ptr: *mut VirtualKeyboard = &mut *s;
    unsafe {
        s.registry = wl_ffi::display_get_registry(display);
        wl_ffi::wl_proxy_add_listener(
            s.registry,
            (&KBD_LISTENER as *const WlRegistryListener).cast(),
            s_ptr.cast(),
        );
        wl_ffi::wl_display_roundtrip(display);
        if s.vkbd_mgr.is_null() || s.seat.is_null() {
            close_keyboard(s);
            return Err("zwp_virtual_keyboard_manager_v1 unavailable".to_string());
        }
        let (xkb, km_bytes) = match open_us_keymap() {
            Ok(v) => v,
            Err(e) => {
                close_keyboard(s);
                return Err(e);
            }
        };
        s.xkb = Some(xkb);
        let file = match create_unlinked_keymap_file(&km_bytes) {
            Ok(f) => f,
            Err(e) => {
                close_keyboard(s);
                return Err(format!("keymap temp file: {e}"));
            }
        };
        let mgr_ver = wl_ffi::wl_proxy_get_version(s.vkbd_mgr);
        s.vkbd = wl_ffi::wl_proxy_marshal_flags(
            s.vkbd_mgr,
            0,
            &ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE,
            mgr_ver,
            0,
            s.seat,
            ptr::null::<c_void>(),
        );
        let kbd_ver = wl_ffi::wl_proxy_get_version(s.vkbd);
        wl_ffi::wl_proxy_marshal_flags(
            s.vkbd,
            0,
            ptr::null(),
            kbd_ver,
            0,
            WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
            file.as_raw_fd(),
            km_bytes.len() as u32,
        );
        wl_ffi::wl_display_roundtrip(display);
        drop(file);
    }
    Ok(s)
}

#[allow(clippy::boxed_local)] // Boxed in `open_keyboard` for Wayland listener pointer stability.
pub fn close_keyboard(mut s: Box<VirtualKeyboard>) {
    unsafe {
        if !s.vkbd.is_null() {
            for evdev in s.held_evdev_keys.drain(..).rev() {
                vkbd_key(s.vkbd, evdev, WL_KEYBOARD_KEY_STATE_RELEASED);
            }
            if s.depressed_mods != 0 {
                s.depressed_mods = 0;
                vkbd_mods(s.vkbd, 0);
            }
            wl_ffi::wl_display_flush(s.display);
            wl_ffi::wl_display_roundtrip(s.display);
            sleep_ms(30);
            let ver = wl_ffi::wl_proxy_get_version(s.vkbd);
            wl_ffi::wl_proxy_marshal_flags(
                s.vkbd,
                3,
                ptr::null(),
                ver,
                wl_ffi::WL_MARSHAL_FLAG_DESTROY,
            );
            wl_ffi::wl_display_roundtrip(s.display);
        }
        if let Some(xkb) = s.xkb.take() {
            close_xkb(xkb);
        }
        if !s.vkbd_mgr.is_null() {
            wl_ffi::wl_proxy_destroy(s.vkbd_mgr);
        }
        if !s.seat.is_null() {
            wl_ffi::wl_proxy_destroy(s.seat);
        }
        if !s.registry.is_null() {
            wl_ffi::wl_proxy_destroy(s.registry);
        }
        if !s.display.is_null() {
            wl_ffi::wl_display_disconnect(s.display);
        }
    }
}

fn press_evdev_with_mods(s: &VirtualKeyboard, evdev: u32, extra_mods: u32, hold_ms: u64) {
    let combined = s.depressed_mods | extra_mods;
    unsafe {
        if combined != s.depressed_mods {
            vkbd_mods(s.vkbd, combined);
        }
        vkbd_key(s.vkbd, evdev, WL_KEYBOARD_KEY_STATE_PRESSED);
        wl_ffi::wl_display_roundtrip(s.display);
        sleep_ms(hold_ms);
        vkbd_key(s.vkbd, evdev, WL_KEYBOARD_KEY_STATE_RELEASED);
        if combined != s.depressed_mods {
            vkbd_mods(s.vkbd, s.depressed_mods);
        }
        wl_ffi::wl_display_roundtrip(s.display);
    }
}

pub fn send_combo(s: &VirtualKeyboard, combo: &KeyCombo) -> Result<(), String> {
    let xkb = s.xkb.as_ref().ok_or("xkb keymap unavailable")?;
    let sym = resolve_named_keysym(&combo.key_name);
    let (evdev, needs_shift) =
        lookup_keysym(xkb, sym).ok_or_else(|| format!("unknown key '{}'", combo.key_name))?;
    let mut mods = 0u32;
    if combo.ctrl {
        mods |= xkb.mod_ctrl;
    }
    if combo.shift || needs_shift {
        mods |= xkb.mod_shift;
    }
    if combo.alt {
        mods |= xkb.mod_alt;
    }
    if combo.super_mod {
        mods |= xkb.mod_super;
    }
    press_evdev_with_mods(s, evdev, mods, 25);
    Ok(())
}

pub fn key_down(s: &mut VirtualKeyboard, key_spec: &str) -> Result<(), String> {
    let xkb = s.xkb.as_ref().ok_or("xkb keymap unavailable")?;
    let m = modifier_mask(xkb, key_spec);
    if m != 0 {
        s.depressed_mods |= m;
        unsafe {
            vkbd_mods(s.vkbd, s.depressed_mods);
            wl_ffi::wl_display_roundtrip(s.display);
        }
        return Ok(());
    }
    let (evdev, needs_shift) = lookup_keysym(xkb, resolve_named_keysym(key_spec))
        .ok_or_else(|| format!("unknown key '{key_spec}'"))?;
    let shift_bit = xkb.mod_shift;
    unsafe {
        if needs_shift {
            s.depressed_mods |= shift_bit;
            vkbd_mods(s.vkbd, s.depressed_mods);
        }
        vkbd_key(s.vkbd, evdev, WL_KEYBOARD_KEY_STATE_PRESSED);
        wl_ffi::wl_display_roundtrip(s.display);
    }
    if !s.held_evdev_keys.contains(&evdev) {
        s.held_evdev_keys.push(evdev);
    }
    Ok(())
}

pub fn key_up(s: &mut VirtualKeyboard, key_spec: &str) -> Result<(), String> {
    let xkb = s.xkb.as_ref().ok_or("xkb keymap unavailable")?;
    let m = modifier_mask(xkb, key_spec);
    if m != 0 {
        s.depressed_mods &= !m;
        unsafe {
            vkbd_mods(s.vkbd, s.depressed_mods);
            wl_ffi::wl_display_roundtrip(s.display);
        }
        return Ok(());
    }
    let (evdev, _) = lookup_keysym(xkb, resolve_named_keysym(key_spec))
        .ok_or_else(|| format!("unknown key '{key_spec}'"))?;
    unsafe {
        vkbd_key(s.vkbd, evdev, WL_KEYBOARD_KEY_STATE_RELEASED);
        wl_ffi::wl_display_roundtrip(s.display);
    }
    s.held_evdev_keys.retain(|&k| k != evdev);
    Ok(())
}

/// Copies `text` to Wayland clipboard via `wl-copy` with stdout/stderr routed to
/// `/dev/null` so `wl-copy`'s selection daemon never blocks caller pipes.
pub fn set_clipboard(text: &str) -> bool {
    let Ok(mut child) = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|st| st.success())
}

pub fn type_text(
    s: &VirtualKeyboard,
    text: &str,
    mode: TypeMode,
    enter: bool,
    delay_ms: u64,
) -> Result<bool, String> {
    let mut pasted = false;
    if mode != TypeMode::KeysOnly {
        if set_clipboard(text) {
            sleep_ms(45);
            let paste = KeyCombo {
                ctrl: true,
                shift: is_terminal_app_id(&active_app_id()),
                alt: false,
                super_mod: false,
                key_name: "v".to_string(),
            };
            send_combo(s, &paste)?;
            sleep_ms(45);
            pasted = true;
        } else if mode == TypeMode::PasteOnly || !is_pure_printable_ascii(text) {
            return Err("wl-copy failed for paste".to_string());
        }
    }
    if !pasted {
        let xkb = s.xkb.as_ref().ok_or("xkb keymap unavailable")?;
        for b in text.bytes() {
            if let Some((evdev, shift)) = lookup_keysym(xkb, utf32_to_keysym(u32::from(b))) {
                press_evdev_with_mods(s, evdev, if shift { xkb.mod_shift } else { 0 }, delay_ms);
                sleep_ms(delay_ms);
            }
        }
    }
    if enter {
        sleep_ms(30);
        send_combo(
            s,
            &KeyCombo {
                key_name: "Return".to_string(),
                ..Default::default()
            },
        )?;
    }
    Ok(pasted)
}
