// Protocol interface descriptors for `zwlr_foreign_toplevel_management_unstable_v1`.
#include "wlr_foreign_toplevel_v1.h"

#include <stddef.h>

static const struct wl_interface* ior_wlr_ft_types[] = {
    NULL,
    NULL,
    NULL,
    NULL,
    NULL,
    &zwlr_foreign_toplevel_handle_v1_interface,
    &wl_seat_interface,
    &wl_surface_interface,
    &wl_output_interface,
};

static const struct wl_message zwlr_ft_manager_requests[] = {
    {"stop", "", ior_wlr_ft_types + 0},
};

static const struct wl_message zwlr_ft_manager_events[] = {
    {"toplevel", "n", ior_wlr_ft_types + 5},
    {"finished", "", ior_wlr_ft_types + 0},
};

const struct wl_interface zwlr_foreign_toplevel_manager_v1_interface = {
    "zwlr_foreign_toplevel_manager_v1",
    3,
    1,
    zwlr_ft_manager_requests,
    2,
    zwlr_ft_manager_events,
};

static const struct wl_message zwlr_ft_handle_requests[] = {
    {"set_maximized", "", ior_wlr_ft_types + 0},
    {"unset_maximized", "", ior_wlr_ft_types + 0},
    {"set_minimized", "", ior_wlr_ft_types + 0},
    {"unset_minimized", "", ior_wlr_ft_types + 0},
    {"activate", "o", ior_wlr_ft_types + 6},
    {"close", "", ior_wlr_ft_types + 0},
    {"set_rectangle", "oiiii", ior_wlr_ft_types + 7},
    {"destroy", "", ior_wlr_ft_types + 0},
    {"set_fullscreen", "2?o", ior_wlr_ft_types + 8},
    {"unset_fullscreen", "2", ior_wlr_ft_types + 0},
};

static const struct wl_message zwlr_ft_handle_events[] = {
    {"title", "s", ior_wlr_ft_types + 0},
    {"app_id", "s", ior_wlr_ft_types + 0},
    {"output_enter", "o", ior_wlr_ft_types + 8},
    {"output_leave", "o", ior_wlr_ft_types + 8},
    {"state", "a", ior_wlr_ft_types + 0},
    {"done", "", ior_wlr_ft_types + 0},
    {"closed", "", ior_wlr_ft_types + 0},
    {"parent", "3?o", ior_wlr_ft_types + 5},
};

const struct wl_interface zwlr_foreign_toplevel_handle_v1_interface = {
    "zwlr_foreign_toplevel_handle_v1",
    3,
    10,
    zwlr_ft_handle_requests,
    8,
    zwlr_ft_handle_events,
};
