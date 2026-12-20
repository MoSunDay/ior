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

/// Single reusable ARGB8888 Wayland SHM buffer slot (always pinned in `Box`).
pub struct ShmSlot {
    pub buffer: *mut WlProxy,
    pub ptr: *mut u8,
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

/// Double-buffered SHM slot pair avoiding tearing while compositor reads a frame.
pub struct ShmDoubleBuffer {
    pub slots: [Box<ShmSlot>; 2],
}

static BUFFER_LISTENER: WlBufferListener = WlBufferListener {
    release: on_buffer_release,
};

/// Allocates an empty double-buffered SHM slot pair.
pub fn new_double_buffer() -> ShmDoubleBuffer {
    ShmDoubleBuffer {
        slots: [new_slot(), new_slot()],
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

/// Ensures `slot` holds a mapped ARGB8888 `wl_buffer` of exact `(width, height)`.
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
    if !slot.buffer.is_null()
        && !slot.ptr.is_null()
        && slot.width == width
        && slot.height == height
        && slot.size_bytes == size
    {
        return true;
    }

    destroy_slot(slot);
    let fd = memfd_create(c"ior-cui-shm".as_ptr(), MFD_CLOEXEC);
    if fd < 0 {
        return false;
    }
    if ftruncate(fd, size as i64) != 0 {
        close(fd);
        return false;
    }
    let mapped = mmap(
        ptr::null_mut(),
        size,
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
        size as i32,
    );
    close(fd);
    if pool.is_null() {
        munmap(mapped, size);
        return false;
    }

    let buffer = wl_proxy_marshal_flags(
        pool,
        0,
        &wl_buffer_interface,
        wl_proxy_get_version(pool),
        0,
        ptr::null::<c_void>(),
        0i32,
        width as i32,
        height as i32,
        stride_u32 as i32,
        WL_SHM_FORMAT_ARGB8888,
    );
    wl_proxy_marshal_flags(
        pool,
        1,
        ptr::null(),
        wl_proxy_get_version(pool),
        WL_MARSHAL_FLAG_DESTROY,
    );
    if buffer.is_null() {
        munmap(mapped, size);
        return false;
    }

    slot.buffer = buffer;
    slot.ptr = mapped.cast::<u8>();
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

/// Destroys one SHM slot's `wl_buffer` and unmaps its backing memory.
pub fn destroy_slot(slot: &mut ShmSlot) {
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
    if !slot.ptr.is_null() && slot.size_bytes > 0 {
        unsafe { munmap(slot.ptr.cast::<c_void>(), slot.size_bytes) };
        slot.ptr = ptr::null_mut();
    }
    slot.size_bytes = 0;
    slot.width = 0;
    slot.height = 0;
    slot.busy = false;
}

/// Destroys both slots in `buf`.
pub fn destroy_double_buffer(buf: &mut ShmDoubleBuffer) {
    destroy_slot(&mut buf.slots[0]);
    destroy_slot(&mut buf.slots[1]);
}

fn new_slot() -> Box<ShmSlot> {
    Box::new(ShmSlot {
        buffer: ptr::null_mut(),
        ptr: ptr::null_mut(),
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
