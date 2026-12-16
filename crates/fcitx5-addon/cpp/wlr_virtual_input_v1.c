/* Wire-protocol interface descriptors for:
 * - zwlr_virtual_pointer_manager_v1 / zwlr_virtual_pointer_v1
 * - zwp_virtual_keyboard_manager_v1 / zwp_virtual_keyboard_v1
 * - zxdg_output_manager_v1 / zxdg_output_v1
 */
#include "wlr_virtual_input_v1.h"

static const struct wl_interface* kNullTypes5[] = {
    NULL, NULL, NULL, NULL, NULL,
};

static const struct wl_interface* kCreateVptrTypes[] = {
    &wl_seat_interface,
    &zwlr_virtual_pointer_v1_interface,
};

static const struct wl_interface* kCreateVptrOutputTypes[] = {
    &wl_seat_interface,
    &wl_output_interface,
    &zwlr_virtual_pointer_v1_interface,
};

static const struct wl_message kVptrMgrRequests[] = {
    {"create_virtual_pointer", "?on", kCreateVptrTypes},
    {"destroy", "", kNullTypes5},
    {"create_virtual_pointer_with_output", "2?o?on", kCreateVptrOutputTypes},
};

const struct wl_interface zwlr_virtual_pointer_manager_v1_interface = {
    "zwlr_virtual_pointer_manager_v1", 2, 3, kVptrMgrRequests, 0, NULL,
};

static const struct wl_message kVptrRequests[] = {
    {"motion", "uff", kNullTypes5},
    {"motion_absolute", "uuuuu", kNullTypes5},
    {"button", "uuu", kNullTypes5},
    {"axis", "uuf", kNullTypes5},
    {"frame", "", kNullTypes5},
    {"axis_source", "u", kNullTypes5},
    {"axis_stop", "uu", kNullTypes5},
    {"axis_discrete", "uufi", kNullTypes5},
    {"destroy", "", kNullTypes5},
};

const struct wl_interface zwlr_virtual_pointer_v1_interface = {
    "zwlr_virtual_pointer_v1", 2, 9, kVptrRequests, 0, NULL,
};

static const struct wl_interface* kCreateVkbdTypes[] = {
    &wl_seat_interface,
    &zwp_virtual_keyboard_v1_interface,
};

static const struct wl_message kVkbdMgrRequests[] = {
    {"create_virtual_keyboard", "on", kCreateVkbdTypes},
};

const struct wl_interface zwp_virtual_keyboard_manager_v1_interface = {
    "zwp_virtual_keyboard_manager_v1", 1, 1, kVkbdMgrRequests, 0, NULL,
};

static const struct wl_message kVkbdRequests[] = {
    {"keymap", "uhu", kNullTypes5},
    {"key", "uuu", kNullTypes5},
    {"modifiers", "uuuu", kNullTypes5},
    {"destroy", "", kNullTypes5},
};

const struct wl_interface zwp_virtual_keyboard_v1_interface = {
    "zwp_virtual_keyboard_v1", 1, 4, kVkbdRequests, 0, NULL,
};

static const struct wl_interface* kGetXdgOutputTypes[] = {
    &zxdg_output_v1_interface,
    &wl_output_interface,
};

static const struct wl_message kXdgOutputMgrRequests[] = {
    {"destroy", "", kNullTypes5},
    {"get_xdg_output", "no", kGetXdgOutputTypes},
};

const struct wl_interface zxdg_output_manager_v1_interface = {
    "zxdg_output_manager_v1", 3, 2, kXdgOutputMgrRequests, 0, NULL,
};

static const struct wl_message kXdgOutputRequests[] = {
    {"destroy", "", kNullTypes5},
};

static const struct wl_message kXdgOutputEvents[] = {
    {"logical_position", "ii", kNullTypes5},
    {"logical_size", "ii", kNullTypes5},
    {"done", "", kNullTypes5},
    {"name", "2s", kNullTypes5},
    {"description", "2s", kNullTypes5},
};

const struct wl_interface zxdg_output_v1_interface = {
    "zxdg_output_v1", 3, 1, kXdgOutputRequests, 5, kXdgOutputEvents,
};
