//! Native Rust Wayland virtual pointer (`zwlr_virtual_pointer_manager_v1`)
//! persistent session primitives (`move`, `button`, `click`, `drag_path`, `scroll`).

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::input_parse::{clamp_to_extent, ScreenPoint};
use crate::wl_display::{connect_display, cstr_to_string};
use crate::wl_ffi::{
    self, WlDisplay, WlProxy, WlRegistryListener, WL_POINTER_AXIS_HORIZONTAL_SCROLL,
    WL_POINTER_AXIS_SOURCE_WHEEL, WL_POINTER_AXIS_VERTICAL_SCROLL, WL_POINTER_BUTTON_STATE_PRESSED,
    WL_POINTER_BUTTON_STATE_RELEASED, ZWLR_VIRTUAL_POINTER_MANAGER_V1_INTERFACE,
    ZWLR_VIRTUAL_POINTER_V1_INTERFACE,
};
use crate::wl_screen::{query_screen, DesktopScreen};

pub struct VirtualPointer {
    display: *mut WlDisplay,
    registry: *mut WlProxy,
    seat: *mut WlProxy,
    vptr_mgr: *mut WlProxy,
    vptr: *mut WlProxy,
    screen: DesktopScreen,
    held_buttons: Vec<u32>,
}

pub fn now_ms() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u32
}

pub fn sleep_ms(ms: u64) {
    if ms > 0 {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

extern "C" fn on_ptr_global(
    data: *mut c_void,
    reg: *mut WlProxy,
    name: u32,
    iface: *const c_char,
    ver: u32,
) {
    if data.is_null() || iface.is_null() {
        return;
    }
    let s = unsafe { &mut *(data as *mut VirtualPointer) };
    let nm = cstr_to_string(iface);
    unsafe {
        if nm == "wl_seat" && s.seat.is_null() {
            s.seat = wl_ffi::registry_bind(reg, name, &wl_ffi::wl_seat_interface, 1);
        } else if nm == "zwlr_virtual_pointer_manager_v1" && s.vptr_mgr.is_null() {
            s.vptr_mgr = wl_ffi::registry_bind(
                reg,
                name,
                &ZWLR_VIRTUAL_POINTER_MANAGER_V1_INTERFACE,
                ver.min(2),
            );
        }
    }
}

extern "C" fn on_ptr_remove(_: *mut c_void, _: *mut WlProxy, _: u32) {}

static PTR_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_ptr_global,
    global_remove: on_ptr_remove,
};

pub fn open_pointer() -> Result<Box<VirtualPointer>, String> {
    let screen =
        query_screen().ok_or_else(|| "unable to determine desktop screen size".to_string())?;
    let display = unsafe { connect_display() };
    if display.is_null() {
        return Err("Wayland display unavailable".to_string());
    }
    let mut s = Box::new(VirtualPointer {
        display,
        registry: ptr::null_mut(),
        seat: ptr::null_mut(),
        vptr_mgr: ptr::null_mut(),
        vptr: ptr::null_mut(),
        screen,
        held_buttons: Vec::new(),
    });
    let s_ptr: *mut VirtualPointer = &mut *s;
    unsafe {
        s.registry = wl_ffi::display_get_registry(display);
        wl_ffi::wl_proxy_add_listener(
            s.registry,
            (&PTR_LISTENER as *const WlRegistryListener).cast(),
            s_ptr.cast(),
        );
        wl_ffi::wl_display_roundtrip(display);
        if s.vptr_mgr.is_null() {
            close_pointer(s);
            return Err("zwlr_virtual_pointer_manager_v1 unavailable".to_string());
        }
        let ver = wl_ffi::wl_proxy_get_version(s.vptr_mgr);
        s.vptr = wl_ffi::wl_proxy_marshal_flags(
            s.vptr_mgr,
            0,
            &ZWLR_VIRTUAL_POINTER_V1_INTERFACE,
            ver,
            0,
            s.seat,
            ptr::null::<c_void>(),
        );
        wl_ffi::wl_display_roundtrip(display);
    }
    if s.vptr.is_null() {
        close_pointer(s);
        return Err("failed to create virtual pointer".to_string());
    }
    Ok(s)
}

#[allow(clippy::boxed_local)] // Boxed in `open_pointer` for Wayland listener pointer stability.
pub fn close_pointer(mut s: Box<VirtualPointer>) {
    unsafe {
        if !s.vptr.is_null() {
            let ver = wl_ffi::wl_proxy_get_version(s.vptr);
            for btn in s.held_buttons.drain(..).rev() {
                wl_ffi::wl_proxy_marshal_flags(
                    s.vptr,
                    2,
                    ptr::null(),
                    ver,
                    0,
                    now_ms(),
                    btn,
                    WL_POINTER_BUTTON_STATE_RELEASED,
                );
                wl_ffi::wl_proxy_marshal_flags(s.vptr, 4, ptr::null(), ver, 0);
            }
            wl_ffi::wl_display_flush(s.display);
            wl_ffi::wl_display_roundtrip(s.display);
            sleep_ms(25);
            wl_ffi::wl_proxy_marshal_flags(
                s.vptr,
                8,
                ptr::null(),
                ver,
                wl_ffi::WL_MARSHAL_FLAG_DESTROY,
            );
            wl_ffi::wl_display_roundtrip(s.display);
        }
        if !s.vptr_mgr.is_null() {
            wl_ffi::wl_proxy_marshal_flags(
                s.vptr_mgr,
                1,
                ptr::null(),
                wl_ffi::wl_proxy_get_version(s.vptr_mgr),
                wl_ffi::WL_MARSHAL_FLAG_DESTROY,
            );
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

pub fn move_abs(s: &mut VirtualPointer, x: i32, y: i32) {
    let cx = clamp_to_extent(x, s.screen.min_x, s.screen.width);
    let cy = clamp_to_extent(y, s.screen.min_y, s.screen.height);
    unsafe {
        let ver = wl_ffi::wl_proxy_get_version(s.vptr);
        wl_ffi::wl_proxy_marshal_flags(
            s.vptr,
            1,
            ptr::null(),
            ver,
            0,
            now_ms(),
            cx,
            cy,
            s.screen.width as u32,
            s.screen.height as u32,
        );
        wl_ffi::wl_proxy_marshal_flags(s.vptr, 4, ptr::null(), ver, 0);
    }
}

pub fn roundtrip(s: &VirtualPointer) {
    unsafe {
        wl_ffi::wl_display_roundtrip(s.display);
    }
}

pub fn button_event(s: &mut VirtualPointer, button: u32, pressed: bool) {
    let state = if pressed {
        WL_POINTER_BUTTON_STATE_PRESSED
    } else {
        WL_POINTER_BUTTON_STATE_RELEASED
    };
    unsafe {
        let ver = wl_ffi::wl_proxy_get_version(s.vptr);
        wl_ffi::wl_proxy_marshal_flags(s.vptr, 2, ptr::null(), ver, 0, now_ms(), button, state);
        wl_ffi::wl_proxy_marshal_flags(s.vptr, 4, ptr::null(), ver, 0);
        wl_ffi::wl_display_roundtrip(s.display);
    }
    if pressed {
        if !s.held_buttons.contains(&button) {
            s.held_buttons.push(button);
        }
    } else {
        s.held_buttons.retain(|&b| b != button);
    }
}

pub fn click_at(s: &mut VirtualPointer, x: i32, y: i32, button: u32, count: u32) {
    move_abs(s, x, y);
    roundtrip(s);
    sleep_ms(25);
    for k in 0..count {
        button_event(s, button, true);
        sleep_ms(35);
        button_event(s, button, false);
        if k + 1 < count {
            sleep_ms(75);
        }
    }
}

pub fn drag_path(
    s: &mut VirtualPointer,
    path: &[ScreenPoint],
    button: u32,
    steps_per_seg: i32,
    duration_ms: i32,
) {
    if path.len() < 2 {
        return;
    }
    move_abs(s, path[0].x, path[0].y);
    roundtrip(s);
    sleep_ms(25);
    button_event(s, button, true);
    let seg_steps = steps_per_seg.max(2);
    let total_steps = ((path.len() - 1) as i32 * seg_steps).max(2);
    let step_delay = (duration_ms / total_steps).max(5) as u64;
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        for step in 1..=seg_steps {
            let t = f64::from(step) / f64::from(seg_steps);
            let nx = (f64::from(a.x) + f64::from(b.x - a.x) * t).round() as i32;
            let ny = (f64::from(a.y) + f64::from(b.y - a.y) * t).round() as i32;
            move_abs(s, nx, ny);
            unsafe { wl_ffi::wl_display_flush(s.display) };
            sleep_ms(step_delay);
        }
    }
    button_event(s, button, false);
}

pub fn scroll_steps(
    s: &mut VirtualPointer,
    raw_dir: &str,
    steps: i32,
    step_px: i32,
    at: Option<ScreenPoint>,
) -> bool {
    let (axis, sign) = match raw_dir.to_ascii_lowercase().as_str() {
        "down" => (WL_POINTER_AXIS_VERTICAL_SCROLL, 1i32),
        "up" => (WL_POINTER_AXIS_VERTICAL_SCROLL, -1i32),
        "right" => (WL_POINTER_AXIS_HORIZONTAL_SCROLL, 1i32),
        "left" => (WL_POINTER_AXIS_HORIZONTAL_SCROLL, -1i32),
        _ => return false,
    };
    if let Some(pt) = at {
        move_abs(s, pt.x, pt.y);
        roundtrip(s);
        sleep_ms(25);
    }
    unsafe {
        let ver = wl_ffi::wl_proxy_get_version(s.vptr);
        for _ in 0..steps {
            let val = wl_ffi::wl_fixed_from_int(sign * step_px);
            wl_ffi::wl_proxy_marshal_flags(
                s.vptr,
                5,
                ptr::null(),
                ver,
                0,
                WL_POINTER_AXIS_SOURCE_WHEEL,
            );
            wl_ffi::wl_proxy_marshal_flags(
                s.vptr,
                7,
                ptr::null(),
                ver,
                0,
                now_ms(),
                axis,
                val,
                sign,
            );
            wl_ffi::wl_proxy_marshal_flags(s.vptr, 4, ptr::null(), ver, 0);
            wl_ffi::wl_display_roundtrip(s.display);
            sleep_ms(20);
        }
    }
    true
}
