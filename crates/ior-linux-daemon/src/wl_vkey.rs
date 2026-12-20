//! Wayland `zwp_virtual_keyboard_v1` key-forwarding helper for `input-method-v2`.
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Uploads the active XKB keymap fd via `memfd_create`, forwards unconsumed
//! key/modifier events, and filters orphan key-releases whose press was consumed
//! by `ior`.

use std::collections::HashSet;
use std::ffi::c_void;
use std::os::fd::RawFd;
use std::ptr;

use crate::sys_ffi::{close, lseek, memfd_create, write, MFD_CLOEXEC, SEEK_SET};
use crate::wl_im_proto::{
    ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE, ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE,
};
use crate::wl_proto::{
    self, wl_proxy_destroy, wl_proxy_get_version, wl_proxy_marshal_flags, WlProxy,
    WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, WL_KEYBOARD_KEY_STATE_PRESSED,
    WL_KEYBOARD_KEY_STATE_RELEASED, WL_MARSHAL_FLAG_DESTROY,
};

/// Owned `zwp_virtual_keyboard_v1` proxy + consumed-press orphan-release filter.
pub struct VirtualKeyboard {
    pub manager: *mut WlProxy,
    pub vkey: *mut WlProxy,
    pub keymap_uploaded: bool,
    pub suppressed_keys: HashSet<u32>,
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        destroy_virtual_keyboard(self);
    }
}

/// Allocates an unbound `VirtualKeyboard` handle.
pub fn new_virtual_keyboard() -> VirtualKeyboard {
    VirtualKeyboard {
        manager: ptr::null_mut(),
        vkey: ptr::null_mut(),
        keymap_uploaded: false,
        suppressed_keys: HashSet::new(),
    }
}

/// Binds `zwp_virtual_keyboard_manager_v1` from the Wayland registry.
///
/// # Safety
/// `registry` must be a valid `wl_registry` proxy.
pub unsafe fn bind_manager(vk: &mut VirtualKeyboard, registry: *mut WlProxy, name: u32) -> bool {
    if registry.is_null() || !vk.manager.is_null() {
        return false;
    }
    let proxy = wl_proto::registry_bind(
        registry,
        name,
        &ZWP_VIRTUAL_KEYBOARD_MANAGER_V1_INTERFACE,
        1,
    );
    if proxy.is_null() {
        return false;
    }
    vk.manager = proxy;
    true
}

/// Lazily creates `zwp_virtual_keyboard_v1` for `seat` (opcode 0 on manager).
///
/// # Safety
/// `seat` must be a valid `wl_seat` proxy bound on the same `wl_display`.
pub unsafe fn ensure_created(vk: &mut VirtualKeyboard, seat: *mut WlProxy) -> bool {
    if !vk.vkey.is_null() {
        return true;
    }
    if vk.manager.is_null() || seat.is_null() {
        return false;
    }
    let proxy = wl_proxy_marshal_flags(
        vk.manager,
        0,
        &ZWP_VIRTUAL_KEYBOARD_V1_INTERFACE,
        wl_proxy_get_version(vk.manager),
        0,
        seat,
        ptr::null::<c_void>(),
    );
    if proxy.is_null() {
        return false;
    }
    vk.vkey = proxy;
    vk.keymap_uploaded = false;
    true
}

/// Uploads an already-open XKB keymap `fd` (`size` bytes) to the virtual keyboard.
pub fn upload_keymap_fd(vk: &mut VirtualKeyboard, fd: RawFd, size: u32) -> bool {
    if vk.vkey.is_null() || fd < 0 || size == 0 {
        return false;
    }
    unsafe {
        wl_proxy_marshal_flags(
            vk.vkey,
            0,
            ptr::null(),
            wl_proxy_get_version(vk.vkey),
            0,
            WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1,
            fd,
            size,
        );
    }
    vk.keymap_uploaded = true;
    true
}

/// Uploads NUL-terminated XKB keymap bytes via a private `memfd_create` fd.
pub fn upload_keymap_bytes(vk: &mut VirtualKeyboard, bytes: &[u8]) -> bool {
    if vk.vkey.is_null() || bytes.is_empty() {
        return false;
    }
    let fd = unsafe { memfd_create(c"ior-vkey-keymap".as_ptr(), MFD_CLOEXEC) };
    if fd < 0 {
        return false;
    }
    let ok = write_all_fd(fd, bytes)
        && unsafe { lseek(fd, 0, SEEK_SET) } == 0
        && upload_keymap_fd(vk, fd, bytes.len() as u32);
    unsafe { close(fd) };
    ok
}

/// Marks `keycode` press as consumed by `ior`, suppressing its matching release.
pub fn record_consumed_press(vk: &mut VirtualKeyboard, keycode: u32) {
    vk.suppressed_keys.insert(keycode);
}

/// Clears tracked consumed keycodes (e.g. on deactivate or focus reset).
pub fn clear_suppressed(vk: &mut VirtualKeyboard) {
    vk.suppressed_keys.clear();
}

/// Pure filter deciding whether `(keycode, is_release)` may be forwarded.
///
/// Returns `false` when `is_release` matches a press previously consumed by
/// `ior`, preventing orphan key-up delivery to applications.
pub fn should_forward_key(vk: &mut VirtualKeyboard, keycode: u32, is_release: bool) -> bool {
    !(is_release && vk.suppressed_keys.remove(&keycode))
}

/// Forwards an unconsumed key press/release via `zwp_virtual_keyboard_v1::key` (opcode 1).
pub fn send_key(vk: &mut VirtualKeyboard, time: u32, keycode: u32, is_release: bool) -> bool {
    if !should_forward_key(vk, keycode, is_release) || vk.vkey.is_null() {
        return false;
    }
    let kstate = if is_release {
        WL_KEYBOARD_KEY_STATE_RELEASED
    } else {
        WL_KEYBOARD_KEY_STATE_PRESSED
    };
    unsafe {
        wl_proxy_marshal_flags(
            vk.vkey,
            1,
            ptr::null(),
            wl_proxy_get_version(vk.vkey),
            0,
            time,
            keycode,
            kstate,
        );
    }
    true
}

/// Forwards modifier masks via `zwp_virtual_keyboard_v1::modifiers` (opcode 2).
pub fn send_modifiers(
    vk: &VirtualKeyboard,
    depressed: u32,
    latched: u32,
    locked: u32,
    group: u32,
) -> bool {
    if vk.vkey.is_null() {
        return false;
    }
    unsafe {
        wl_proxy_marshal_flags(
            vk.vkey,
            2,
            ptr::null(),
            wl_proxy_get_version(vk.vkey),
            0,
            depressed,
            latched,
            locked,
            group,
        );
    }
    true
}

/// Destroys owned `zwp_virtual_keyboard_v1` and manager proxies safely.
pub fn destroy_virtual_keyboard(vk: &mut VirtualKeyboard) {
    vk.suppressed_keys.clear();
    vk.keymap_uploaded = false;
    if !vk.vkey.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                vk.vkey,
                3,
                ptr::null(),
                wl_proxy_get_version(vk.vkey),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        vk.vkey = ptr::null_mut();
    }
    if !vk.manager.is_null() {
        unsafe { wl_proxy_destroy(vk.manager) };
        vk.manager = ptr::null_mut();
    }
}

fn write_all_fd(fd: RawFd, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let n = unsafe { write(fd, data.as_ptr().cast::<c_void>(), data.len()) };
        if n <= 0 {
            return false;
        }
        data = &data[n as usize..];
    }
    true
}
