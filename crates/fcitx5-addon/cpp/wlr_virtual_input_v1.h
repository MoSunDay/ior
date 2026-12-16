/* Minimal Wayland client bindings for:
 * - zwlr_virtual_pointer_manager_v1 / zwlr_virtual_pointer_v1 (v2)
 * - zwp_virtual_keyboard_manager_v1 / zwp_virtual_keyboard_v1 (v1)
 * - zxdg_output_manager_v1 / zxdg_output_v1 (v3)
 * Pure C, zero external codegen dependencies at build time.
 */
#ifndef IOR_WLR_VIRTUAL_INPUT_V1_H
#define IOR_WLR_VIRTUAL_INPUT_V1_H

#include <stdint.h>
#include <wayland-client.h>

#ifdef __cplusplus
extern "C" {
#endif

struct zwlr_virtual_pointer_manager_v1;
struct zwlr_virtual_pointer_v1;
struct zwp_virtual_keyboard_manager_v1;
struct zwp_virtual_keyboard_v1;
struct zxdg_output_manager_v1;
struct zxdg_output_v1;

extern const struct wl_interface zwlr_virtual_pointer_manager_v1_interface;
extern const struct wl_interface zwlr_virtual_pointer_v1_interface;
extern const struct wl_interface zwp_virtual_keyboard_manager_v1_interface;
extern const struct wl_interface zwp_virtual_keyboard_v1_interface;
extern const struct wl_interface zxdg_output_manager_v1_interface;
extern const struct wl_interface zxdg_output_v1_interface;

/* --- zwlr_virtual_pointer_manager_v1 --- */
static inline struct zwlr_virtual_pointer_v1*
zwlr_virtual_pointer_manager_v1_create_virtual_pointer(
    struct zwlr_virtual_pointer_manager_v1* mgr, struct wl_seat* seat) {
    return (struct zwlr_virtual_pointer_v1*)wl_proxy_marshal_flags(
        (struct wl_proxy*)mgr, 0, &zwlr_virtual_pointer_v1_interface,
        wl_proxy_get_version((struct wl_proxy*)mgr), 0, seat, NULL);
}

static inline void zwlr_virtual_pointer_manager_v1_destroy(
    struct zwlr_virtual_pointer_manager_v1* mgr) {
    wl_proxy_marshal_flags((struct wl_proxy*)mgr, 1, NULL,
                           wl_proxy_get_version((struct wl_proxy*)mgr),
                           WL_MARSHAL_FLAG_DESTROY);
}

static inline struct zwlr_virtual_pointer_v1*
zwlr_virtual_pointer_manager_v1_create_virtual_pointer_with_output(
    struct zwlr_virtual_pointer_manager_v1* mgr, struct wl_seat* seat,
    struct wl_output* output) {
    return (struct zwlr_virtual_pointer_v1*)wl_proxy_marshal_flags(
        (struct wl_proxy*)mgr, 2, &zwlr_virtual_pointer_v1_interface,
        wl_proxy_get_version((struct wl_proxy*)mgr), 0, seat, output, NULL);
}

/* --- zwlr_virtual_pointer_v1 --- */
static inline void zwlr_virtual_pointer_v1_motion(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, wl_fixed_t dx,
    wl_fixed_t dy) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 0, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, dx, dy);
}

static inline void zwlr_virtual_pointer_v1_motion_absolute(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, uint32_t x, uint32_t y,
    uint32_t x_extent, uint32_t y_extent) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 1, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, x, y, x_extent, y_extent);
}

static inline void zwlr_virtual_pointer_v1_button(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, uint32_t button,
    uint32_t state) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 2, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, button, state);
}

static inline void zwlr_virtual_pointer_v1_axis(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, uint32_t axis,
    wl_fixed_t value) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 3, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, axis, value);
}

static inline void zwlr_virtual_pointer_v1_frame(
    struct zwlr_virtual_pointer_v1* ptr) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 4, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0);
}

static inline void zwlr_virtual_pointer_v1_axis_source(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t axis_source) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 5, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           axis_source);
}

static inline void zwlr_virtual_pointer_v1_axis_stop(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, uint32_t axis) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 6, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, axis);
}

static inline void zwlr_virtual_pointer_v1_axis_discrete(
    struct zwlr_virtual_pointer_v1* ptr, uint32_t time, uint32_t axis,
    wl_fixed_t value, int32_t discrete) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 7, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr), 0,
                           time, axis, value, discrete);
}

static inline void zwlr_virtual_pointer_v1_destroy(
    struct zwlr_virtual_pointer_v1* ptr) {
    wl_proxy_marshal_flags((struct wl_proxy*)ptr, 8, NULL,
                           wl_proxy_get_version((struct wl_proxy*)ptr),
                           WL_MARSHAL_FLAG_DESTROY);
}

/* --- zwp_virtual_keyboard_manager_v1 / zwp_virtual_keyboard_v1 --- */
static inline struct zwp_virtual_keyboard_v1*
zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(
    struct zwp_virtual_keyboard_manager_v1* mgr, struct wl_seat* seat) {
    return (struct zwp_virtual_keyboard_v1*)wl_proxy_marshal_flags(
        (struct wl_proxy*)mgr, 0, &zwp_virtual_keyboard_v1_interface,
        wl_proxy_get_version((struct wl_proxy*)mgr), 0, seat, NULL);
}

static inline void zwp_virtual_keyboard_manager_v1_destroy(
    struct zwp_virtual_keyboard_manager_v1* mgr) {
    wl_proxy_destroy((struct wl_proxy*)mgr);
}

static inline void zwp_virtual_keyboard_v1_keymap(
    struct zwp_virtual_keyboard_v1* kbd, uint32_t format, int32_t fd,
    uint32_t size) {
    wl_proxy_marshal_flags((struct wl_proxy*)kbd, 0, NULL,
                           wl_proxy_get_version((struct wl_proxy*)kbd), 0,
                           format, fd, size);
}

static inline void zwp_virtual_keyboard_v1_key(
    struct zwp_virtual_keyboard_v1* kbd, uint32_t time, uint32_t key,
    uint32_t state) {
    wl_proxy_marshal_flags((struct wl_proxy*)kbd, 1, NULL,
                           wl_proxy_get_version((struct wl_proxy*)kbd), 0,
                           time, key, state);
}

static inline void zwp_virtual_keyboard_v1_modifiers(
    struct zwp_virtual_keyboard_v1* kbd, uint32_t mods_depressed,
    uint32_t mods_latched, uint32_t mods_locked, uint32_t group) {
    wl_proxy_marshal_flags((struct wl_proxy*)kbd, 2, NULL,
                           wl_proxy_get_version((struct wl_proxy*)kbd), 0,
                           mods_depressed, mods_latched, mods_locked, group);
}

static inline void zwp_virtual_keyboard_v1_destroy(
    struct zwp_virtual_keyboard_v1* kbd) {
    wl_proxy_marshal_flags((struct wl_proxy*)kbd, 3, NULL,
                           wl_proxy_get_version((struct wl_proxy*)kbd),
                           WL_MARSHAL_FLAG_DESTROY);
}

/* --- zxdg_output_manager_v1 / zxdg_output_v1 --- */
struct zxdg_output_v1_listener {
    void (*logical_position)(void* data, struct zxdg_output_v1* output,
                             int32_t x, int32_t y);
    void (*logical_size)(void* data, struct zxdg_output_v1* output,
                         int32_t width, int32_t height);
    void (*done)(void* data, struct zxdg_output_v1* output);
    void (*name)(void* data, struct zxdg_output_v1* output, const char* name);
    void (*description)(void* data, struct zxdg_output_v1* output,
                        const char* description);
};

static inline int zxdg_output_v1_add_listener(
    struct zxdg_output_v1* output,
    const struct zxdg_output_v1_listener* listener, void* data) {
    return wl_proxy_add_listener((struct wl_proxy*)output,
                                 (void (**)(void))listener, data);
}

static inline void zxdg_output_manager_v1_destroy(
    struct zxdg_output_manager_v1* mgr) {
    wl_proxy_marshal_flags((struct wl_proxy*)mgr, 0, NULL,
                           wl_proxy_get_version((struct wl_proxy*)mgr),
                           WL_MARSHAL_FLAG_DESTROY);
}

static inline struct zxdg_output_v1* zxdg_output_manager_v1_get_xdg_output(
    struct zxdg_output_manager_v1* mgr, struct wl_output* output) {
    return (struct zxdg_output_v1*)wl_proxy_marshal_flags(
        (struct wl_proxy*)mgr, 1, &zxdg_output_v1_interface,
        wl_proxy_get_version((struct wl_proxy*)mgr), 0, NULL, output);
}

static inline void zxdg_output_v1_destroy(struct zxdg_output_v1* output) {
    wl_proxy_marshal_flags((struct wl_proxy*)output, 0, NULL,
                           wl_proxy_get_version((struct wl_proxy*)output),
                           WL_MARSHAL_FLAG_DESTROY);
}

#ifdef __cplusplus
}
#endif

#endif
