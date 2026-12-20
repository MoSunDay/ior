// Pure-functional Wayland `wl_shm` double-buffered `memfd` slot helpers
// (internal to `cui_wayland.cpp`, 0 `class`).
#ifndef FCITX5_IOR_CUI_WAYLAND_SHM_H_
#define FCITX5_IOR_CUI_WAYLAND_SHM_H_

#include "cui_wayland.h"

#include <wayland-client.h>

#include <sys/mman.h>
#include <unistd.h>

namespace ior {
namespace wayland_shm {

inline void releaseSlot(CuiShmSlot& slot) {
    if (slot.buffer != nullptr) {
        wl_buffer_destroy(slot.buffer);
        slot.buffer = nullptr;
    }
    if (slot.data != nullptr && slot.capacity > 0) {
        ::munmap(slot.data, slot.capacity);
        slot.data = nullptr;
    }
    slot.capacity = 0;
    slot.width = 0;
    slot.height = 0;
    slot.busy = false;
}

inline void onBufferRelease(void* data, wl_buffer*) {
    static_cast<CuiShmSlot*>(data)->busy = false;
}

inline const wl_buffer_listener& bufferListener() {
    static const wl_buffer_listener kListener = {onBufferRelease};
    return kListener;
}

inline bool ensureSlot(wl_shm* shm, CuiShmSlot& slot, uint32_t w, uint32_t h) {
    if (shm == nullptr || w == 0 || h == 0) {
        return false;
    }
    if (slot.buffer != nullptr && slot.width == w && slot.height == h) {
        return true;
    }
    releaseSlot(slot);
    const size_t stride = static_cast<size_t>(w) * 4u;
    const size_t size = stride * static_cast<size_t>(h);
    const int fd = ::memfd_create("ior-cui-shm", MFD_CLOEXEC);
    if (fd < 0) {
        return false;
    }
    if (::ftruncate(fd, static_cast<off_t>(size)) != 0) {
        ::close(fd);
        return false;
    }
    void* mapped =
        ::mmap(nullptr, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (mapped == MAP_FAILED) {
        ::close(fd);
        return false;
    }
    wl_shm_pool* pool = wl_shm_create_pool(shm, fd, static_cast<int32_t>(size));
    ::close(fd);
    if (pool == nullptr) {
        ::munmap(mapped, size);
        return false;
    }
    wl_buffer* buf = wl_shm_pool_create_buffer(
        pool, 0, static_cast<int32_t>(w), static_cast<int32_t>(h),
        static_cast<int32_t>(stride), WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    if (buf == nullptr) {
        ::munmap(mapped, size);
        return false;
    }
    wl_buffer_add_listener(buf, &bufferListener(), &slot);
    slot.buffer = buf;
    slot.data = static_cast<uint8_t*>(mapped);
    slot.capacity = size;
    slot.width = w;
    slot.height = h;
    slot.busy = false;
    return true;
}

} // namespace wayland_shm
} // namespace ior

#endif // FCITX5_IOR_CUI_WAYLAND_SHM_H_
