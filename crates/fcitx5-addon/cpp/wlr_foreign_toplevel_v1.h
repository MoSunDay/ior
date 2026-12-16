// Minimal zero-dependency Wayland client bindings for
// `zwlr_foreign_toplevel_management_unstable_v1` (v1..v3, MIT wlroots protocol).
#ifndef FCITX5_IOR_WLR_FOREIGN_TOPLEVEL_V1_H_
#define FCITX5_IOR_WLR_FOREIGN_TOPLEVEL_V1_H_

#include <stdint.h>
#include <wayland-client.h>

#ifdef __cplusplus
extern "C" {
#endif

struct zwlr_foreign_toplevel_manager_v1;
struct zwlr_foreign_toplevel_handle_v1;

extern const struct wl_interface zwlr_foreign_toplevel_manager_v1_interface;
extern const struct wl_interface zwlr_foreign_toplevel_handle_v1_interface;

enum zwlr_foreign_toplevel_handle_v1_state {
    ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_MAXIMIZED = 0,
    ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_MINIMIZED = 1,
    ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_ACTIVATED = 2,
    ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_FULLSCREEN = 3,
};

struct zwlr_foreign_toplevel_manager_v1_listener {
    void (*toplevel)(void* data,
                     struct zwlr_foreign_toplevel_manager_v1* manager,
                     struct zwlr_foreign_toplevel_handle_v1* toplevel);
    void (*finished)(void* data,
                     struct zwlr_foreign_toplevel_manager_v1* manager);
};

struct zwlr_foreign_toplevel_handle_v1_listener {
    void (*title)(void* data,
                  struct zwlr_foreign_toplevel_handle_v1* handle,
                  const char* title);
    void (*app_id)(void* data,
                   struct zwlr_foreign_toplevel_handle_v1* handle,
                   const char* app_id);
    void (*output_enter)(void* data,
                         struct zwlr_foreign_toplevel_handle_v1* handle,
                         struct wl_output* output);
    void (*output_leave)(void* data,
                         struct zwlr_foreign_toplevel_handle_v1* handle,
                         struct wl_output* output);
    void (*state)(void* data,
                  struct zwlr_foreign_toplevel_handle_v1* handle,
                  struct wl_array* state);
    void (*done)(void* data, struct zwlr_foreign_toplevel_handle_v1* handle);
    void (*closed)(void* data, struct zwlr_foreign_toplevel_handle_v1* handle);
    void (*parent)(void* data,
                   struct zwlr_foreign_toplevel_handle_v1* handle,
                   struct zwlr_foreign_toplevel_handle_v1* parent);
};

static inline int zwlr_foreign_toplevel_manager_v1_add_listener(
    struct zwlr_foreign_toplevel_manager_v1* mgr,
    const struct zwlr_foreign_toplevel_manager_v1_listener* listener,
    void* data) {
    return wl_proxy_add_listener((struct wl_proxy*)mgr,
                                 (void (**)(void))listener, data);
}

static inline void zwlr_foreign_toplevel_manager_v1_stop(
    struct zwlr_foreign_toplevel_manager_v1* mgr) {
    wl_proxy_marshal((struct wl_proxy*)mgr, 0);
}

static inline void zwlr_foreign_toplevel_manager_v1_destroy(
    struct zwlr_foreign_toplevel_manager_v1* mgr) {
    wl_proxy_destroy((struct wl_proxy*)mgr);
}

static inline int zwlr_foreign_toplevel_handle_v1_add_listener(
    struct zwlr_foreign_toplevel_handle_v1* handle,
    const struct zwlr_foreign_toplevel_handle_v1_listener* listener,
    void* data) {
    return wl_proxy_add_listener((struct wl_proxy*)handle,
                                 (void (**)(void))listener, data);
}

static inline void zwlr_foreign_toplevel_handle_v1_set_maximized(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 0);
}

static inline void zwlr_foreign_toplevel_handle_v1_unset_maximized(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 1);
}

static inline void zwlr_foreign_toplevel_handle_v1_set_minimized(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 2);
}

static inline void zwlr_foreign_toplevel_handle_v1_unset_minimized(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 3);
}

static inline void zwlr_foreign_toplevel_handle_v1_activate(
    struct zwlr_foreign_toplevel_handle_v1* handle, struct wl_seat* seat) {
    wl_proxy_marshal((struct wl_proxy*)handle, 4, seat);
}

static inline void zwlr_foreign_toplevel_handle_v1_close(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 5);
}

static inline void zwlr_foreign_toplevel_handle_v1_destroy(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 7);
    wl_proxy_destroy((struct wl_proxy*)handle);
}

static inline void zwlr_foreign_toplevel_handle_v1_set_fullscreen(
    struct zwlr_foreign_toplevel_handle_v1* handle, struct wl_output* output) {
    wl_proxy_marshal((struct wl_proxy*)handle, 8, output);
}

static inline void zwlr_foreign_toplevel_handle_v1_unset_fullscreen(
    struct zwlr_foreign_toplevel_handle_v1* handle) {
    wl_proxy_marshal((struct wl_proxy*)handle, 9);
}

#ifdef __cplusplus
} // extern "C"
#endif

#endif // FCITX5_IOR_WLR_FOREIGN_TOPLEVEL_V1_H_
