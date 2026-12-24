//! Pure-Rust Wayland SHM double-buffer allocator (`memfd_create` + `ftruncate`
//! + `mmap` + `wl_shm_pool` + `wl_buffer::release` listener).
//!
//! Pure-functional `struct` + free functions (0 `class`, zero external crates).
//! Each `ShmSlot` is heap-pinned in `Box<ShmSlot>` so the `wl_buffer::release`
//! C callback `user_data` pointer never invalidates.

use std::ffi::c_void;
use std::ptr;

use crate::sys_ffi::{
    close, ftruncate, memfd_create, mmap, munmap, MAP_SHARED, MFD_CLOEXEC, PROT_READ, PROT_WRITE,
};
use crate::wl_proto::{
    wl_buffer_interface, wl_proxy_add_listener, wl_proxy_get_version, wl_proxy_marshal_flags,
    wl_shm_pool_interface, WlBufferListener, WlProxy, WL_MARSHAL_FLAG_DESTROY,
    WL_SHM_FORMAT_ARGB8888,
};

const MAP_FAILED_ADDR: usize = usize::MAX;
const SHM_POOL_GRANULARITY: usize = 65_536;

/// Rounds `size_bytes` up to a 64 KiB boundary so typing resizes reuse the same
/// persistent `memfd` + `mmap` + `wl_shm_pool` without syscall churn.
pub fn align_pool_cap(size_bytes: usize) -> usize {
    size_bytes
        .max(1)
        .div_ceil(SHM_POOL_GRANULARITY)
        .saturating_mul(SHM_POOL_GRANULARITY)
}

/// Single reusable ARGB8888 Wayland SHM buffer slot (always pinned in `Box`)
/// backed by a persistent grow-only `memfd` + `wl_shm_pool`.
pub struct ShmSlot {
    pub buffer: *mut WlProxy,
    pub pool: *mut WlProxy,
    pub fd: i32,
    pub ptr: *mut u8,
    pub pool_cap: usize,
    pub size_bytes: usize,
    pub width: u32,
    pub height: u32,
    pub busy: bool,
}

impl Drop for ShmSlot {
    fn drop(&mut self) {
        destroy_slot(self);
    }
}

/// Double-buffered SHM slot pair plus safe retirement queue for in-flight
/// compositor buffers (never tears or destroys a busy `wl_buffer`).
pub struct ShmDoubleBuffer {
    pub slots: [Box<ShmSlot>; 2],
    pub retired: Vec<Box<ShmSlot>>,
}

const MAX_RETIRED_SLOTS: usize = 4;

static BUFFER_LISTENER: WlBufferListener = WlBufferListener {
    release: on_buffer_release,
};

/// Allocates an empty double-buffered SHM slot pair.
pub fn new_double_buffer() -> ShmDoubleBuffer {
    ShmDoubleBuffer {
        slots: [new_slot(), new_slot()],
        retired: Vec::new(),
    }
}

/// Destroys retired SHM slots whose `wl_buffer::release` callback has fired.
pub fn reap_retired(buf: &mut ShmDoubleBuffer) {
    buf.retired.retain(|slot| slot.busy);
    while buf.retired.len() > MAX_RETIRED_SLOTS {
        let mut oldest = buf.retired.remove(0);
        destroy_slot(&mut oldest);
    }
}

/// Pure helper picking the first non-busy slot index (falls back to 0).
pub fn select_free_slot_index(buf: &ShmDoubleBuffer) -> usize {
    if !buf.slots[0].busy {
        0
    } else if !buf.slots[1].busy {
        1
    } else {
        0
    }
}

/// Acquires a guaranteed non-busy slot index; if both primary slots are still
/// held by the compositor, retires slot 0 cleanly (keeping its `Box<ShmSlot>`
/// pinned until `wl_buffer::release`) and installs a fresh non-busy slot.
pub fn acquire_free_slot_index(buf: &mut ShmDoubleBuffer) -> usize {
    reap_retired(buf);
    if !buf.slots[0].busy {
        return 0;
    }
    if !buf.slots[1].busy {
        return 1;
    }
    let old = std::mem::replace(&mut buf.slots[0], new_slot());
    buf.retired.push(old);
    reap_retired(buf);
    0
}

/// Ensures `slot` holds a mapped ARGB8888 `wl_buffer` of exact `(width, height)`.
///
/// Reuses `slot`'s persistent `memfd` + `mmap` + `wl_shm_pool` across size
/// changes (zero `memfd_create`/`mmap`/`munmap` syscalls when `size <= pool_cap`,
/// and in-place `ftruncate` + remap + `wl_shm_pool::resize` when growing).
///
/// # Safety
/// `shm` must be a valid `wl_shm` proxy; `slot` must remain heap-pinned in `Box`.
pub unsafe fn ensure_slot(shm: *mut WlProxy, slot: &mut ShmSlot, width: u32, height: u32) -> bool {
    if shm.is_null() || width == 0 || height == 0 {
        return false;
    }
    let Some(stride_u32) = width.checked_mul(4) else {
        return false;
    };
    let Some(size_u32) = stride_u32.checked_mul(height) else {
        return false;
    };
    let size = size_u32 as usize;
    if size > i32::MAX as usize {
        return false;
    }
    if !slot.buffer.is_null()
        && !slot.ptr.is_null()
        && slot.width == width
        && slot.height == height
        && slot.size_bytes == size
    {
        return true;
    }

    destroy_slot_buffer(slot);
    let aligned = align_pool_cap(size);
    let want_cap = if aligned <= i32::MAX as usize {
        aligned
    } else {
        size
    };

    if slot.pool.is_null() || slot.fd < 0 || slot.ptr.is_null() {
        destroy_slot(slot);
        let fd = memfd_create(c"ior-cui-shm".as_ptr(), MFD_CLOEXEC);
        if fd < 0 {
            return false;
        }
        if ftruncate(fd, want_cap as i64) != 0 {
            close(fd);
            return false;
        }
        let mapped = mmap(
            ptr::null_mut(),
            want_cap,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            fd,
            0,
        );
        if mapped.is_null() || (mapped as usize) == MAP_FAILED_ADDR {
            close(fd);
            return false;
        }
        let pool = wl_proxy_marshal_flags(
            shm,
            0,
            &wl_shm_pool_interface,
            wl_proxy_get_version(shm),
            0,
            ptr::null::<c_void>(),
            fd,
            want_cap as i32,
        );
        if pool.is_null() {
            munmap(mapped, want_cap);
            close(fd);
            return false;
        }
        slot.fd = fd;
        slot.ptr = mapped.cast::<u8>();
        slot.pool = pool;
        slot.pool_cap = want_cap;
    } else if size > slot.pool_cap {
        if ftruncate(slot.fd, want_cap as i64) != 0 {
            destroy_slot(slot);
            return false;
        }
        let new_mapped = mmap(
            ptr::null_mut(),
            want_cap,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            slot.fd,
            0,
        );
        if new_mapped.is_null() || (new_mapped as usize) == MAP_FAILED_ADDR {
            destroy_slot(slot);
            return false;
        }
        munmap(slot.ptr.cast::<c_void>(), slot.pool_cap);
        slot.ptr = new_mapped.cast::<u8>();
        slot.pool_cap = want_cap;
        // `wl_shm_pool::resize` (opcode 2): monotonically grow existing pool.
        wl_proxy_marshal_flags(
            slot.pool,
            2,
            ptr::null(),
            wl_proxy_get_version(slot.pool),
            0,
            want_cap as i32,
        );
    }

    let buffer = wl_proxy_marshal_flags(
        slot.pool,
        0,
        &wl_buffer_interface,
        wl_proxy_get_version(slot.pool),
        0,
        ptr::null::<c_void>(),
        0i32,
        width as i32,
        height as i32,
        stride_u32 as i32,
        WL_SHM_FORMAT_ARGB8888,
    );
    if buffer.is_null() {
        slot.size_bytes = 0;
        slot.width = 0;
        slot.height = 0;
        return false;
    }

    slot.buffer = buffer;
    slot.size_bytes = size;
    slot.width = width;
    slot.height = height;
    slot.busy = false;

    let data = (slot as *mut ShmSlot).cast::<c_void>();
    let listener = (&BUFFER_LISTENER as *const WlBufferListener).cast::<*const c_void>();
    let _ = wl_proxy_add_listener(buffer, listener, data);
    true
}

/// Copies tightly-packed ARGB8888 / premultiplied BGRA pixel bytes into `slot`.
pub fn write_slot_pixels(slot: &mut ShmSlot, pixels: &[u8]) -> bool {
    if slot.ptr.is_null() || pixels.len() < slot.size_bytes {
        return false;
    }
    unsafe {
        ptr::copy_nonoverlapping(pixels.as_ptr(), slot.ptr, slot.size_bytes);
    }
    true
}

/// Copies premultiplied `0xAARRGGBB` `Canvas.pixels` directly into `slot.ptr`
/// (zero intermediate `bytes_buf`), handling exact-size bulk copy as well as
/// transparent padding or clean cropping when `(src_w, src_h) != (slot.width, slot.height)`.
pub fn write_slot_canvas_u32(slot: &mut ShmSlot, pixels: &[u32], src_w: u32, src_h: u32) -> bool {
    if slot.ptr.is_null() || slot.width == 0 || slot.height == 0 || src_w == 0 || src_h == 0 {
        return false;
    }
    let Some(src_pixels) = (src_w as usize).checked_mul(src_h as usize) else {
        return false;
    };
    let Some(dst_bytes) = (slot.width as usize)
        .checked_mul(slot.height as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return false;
    };
    if pixels.len() < src_pixels || slot.size_bytes < dst_bytes {
        return false;
    }

    #[cfg(target_endian = "little")]
    unsafe {
        if src_w == slot.width && src_h == slot.height {
            ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), slot.ptr, dst_bytes);
            return true;
        }
        ptr::write_bytes(slot.ptr, 0, dst_bytes);
        let copy_w = (src_w as usize).min(slot.width as usize);
        let copy_h = (src_h as usize).min(slot.height as usize);
        let src_stride = src_w as usize;
        let dst_stride_bytes = (slot.width as usize) * 4;
        let row_bytes = copy_w * 4;
        for y in 0..copy_h {
            let src_ptr = pixels.as_ptr().add(y * src_stride).cast::<u8>();
            let dst_ptr = slot.ptr.add(y * dst_stride_bytes);
            ptr::copy_nonoverlapping(src_ptr, dst_ptr, row_bytes);
        }
        true
    }

    #[cfg(not(target_endian = "little"))]
    unsafe {
        ptr::write_bytes(slot.ptr, 0, dst_bytes);
        let copy_w = (src_w as usize).min(slot.width as usize);
        let copy_h = (src_h as usize).min(slot.height as usize);
        let src_stride = src_w as usize;
        let dst_stride_bytes = (slot.width as usize) * 4;
        for y in 0..copy_h {
            let dst_row = slot.ptr.add(y * dst_stride_bytes);
            for x in 0..copy_w {
                let le = pixels[y * src_stride + x].to_le_bytes();
                ptr::copy_nonoverlapping(le.as_ptr(), dst_row.add(x * 4), 4);
            }
        }
        true
    }
}

/// Safely reclaims non-busy SHM slots (`memfd` + `mmap` + `wl_shm_pool`) during
/// extended idle periods without ever touching a slot currently held (`busy`)
/// by the compositor. Returns the number of reclaimed slots.
pub fn reclaim_idle_slots(buf: &mut ShmDoubleBuffer) -> usize {
    let before_retired = buf.retired.len();
    reap_retired(buf);
    if buf.retired.is_empty() {
        buf.retired.shrink_to_fit();
    }
    let mut reclaimed = before_retired.saturating_sub(buf.retired.len());
    for slot in &mut buf.slots {
        let has_res =
            !slot.buffer.is_null() || !slot.pool.is_null() || !slot.ptr.is_null() || slot.fd >= 0;
        if !slot.busy && has_res {
            destroy_slot(slot);
            reclaimed += 1;
        }
    }
    reclaimed
}

fn destroy_slot_buffer(slot: &mut ShmSlot) {
    if !slot.buffer.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                slot.buffer,
                0,
                ptr::null(),
                wl_proxy_get_version(slot.buffer),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        slot.buffer = ptr::null_mut();
    }
    slot.size_bytes = 0;
    slot.width = 0;
    slot.height = 0;
    slot.busy = false;
}

/// Destroys one SHM slot's `wl_buffer`, `wl_shm_pool`, mapping, and `memfd`.
pub fn destroy_slot(slot: &mut ShmSlot) {
    destroy_slot_buffer(slot);
    if !slot.pool.is_null() {
        unsafe {
            wl_proxy_marshal_flags(
                slot.pool,
                1,
                ptr::null(),
                wl_proxy_get_version(slot.pool),
                WL_MARSHAL_FLAG_DESTROY,
            );
        }
        slot.pool = ptr::null_mut();
    }
    if !slot.ptr.is_null() && slot.pool_cap > 0 {
        unsafe { munmap(slot.ptr.cast::<c_void>(), slot.pool_cap) };
        slot.ptr = ptr::null_mut();
    }
    if slot.fd >= 0 {
        unsafe { close(slot.fd) };
        slot.fd = -1;
    }
    slot.pool_cap = 0;
}

/// Destroys both active slots and any retired slots in `buf`.
pub fn destroy_double_buffer(buf: &mut ShmDoubleBuffer) {
    destroy_slot(&mut buf.slots[0]);
    destroy_slot(&mut buf.slots[1]);
    for mut slot in buf.retired.drain(..) {
        destroy_slot(&mut slot);
    }
}

fn new_slot() -> Box<ShmSlot> {
    Box::new(ShmSlot {
        buffer: ptr::null_mut(),
        pool: ptr::null_mut(),
        fd: -1,
        ptr: ptr::null_mut(),
        pool_cap: 0,
        size_bytes: 0,
        width: 0,
        height: 0,
        busy: false,
    })
}

extern "C" fn on_buffer_release(data: *mut c_void, _: *mut WlProxy) {
    if !data.is_null() {
        let slot = unsafe { &mut *data.cast::<ShmSlot>() };
        slot.busy = false;
    }
}
