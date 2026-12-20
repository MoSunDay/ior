// Minimal stable XCB wire ABI structs and constants for dynamic `libxcb.so.1`
// loading (internal to `cui_x11.cpp`, 0 `class`).
#ifndef FCITX5_IOR_CUI_X11_WIRE_H_
#define FCITX5_IOR_CUI_X11_WIRE_H_

#include <cstdint>

namespace ior {
namespace x11_wire {

struct XcbGenericEvent {
    uint8_t response_type;
    uint8_t pad0;
    uint16_t sequence;
    uint32_t pad[7];
    uint32_t full_sequence;
};
struct XcbMotionEvent {
    uint8_t response_type;
    uint8_t detail;
    uint16_t sequence;
    uint32_t time;
    uint32_t root;
    uint32_t event;
    uint32_t child;
    int16_t root_x;
    int16_t root_y;
    int16_t event_x;
    int16_t event_y;
    uint16_t state;
    uint8_t same_screen;
    uint8_t pad0;
};
struct XcbVisualType {
    uint32_t visual_id;
    uint8_t visual_class;
    uint8_t bits_per_rgb_value;
    uint16_t colormap_entries;
    uint32_t red_mask;
    uint32_t green_mask;
    uint32_t blue_mask;
    uint8_t pad0[4];
};
struct XcbVisualIter {
    XcbVisualType* data;
    int rem;
    int index;
};
struct XcbDepth {
    uint8_t depth;
    uint8_t pad0;
    uint16_t visuals_len;
    uint8_t pad1[4];
};
struct XcbDepthIter {
    XcbDepth* data;
    int rem;
    int index;
};
struct XcbScreen {
    uint32_t root;
    uint32_t default_colormap;
    uint32_t white_pixel;
    uint32_t black_pixel;
    uint32_t current_input_masks;
    uint16_t width_in_pixels;
    uint16_t height_in_pixels;
    uint16_t width_in_millimeters;
    uint16_t height_in_millimeters;
    uint16_t min_installed_maps;
    uint16_t max_installed_maps;
    uint32_t root_visual;
    uint8_t backing_stores;
    uint8_t save_unders;
    uint8_t root_depth;
    uint8_t allowed_depths_len;
};
struct XcbScreenIter {
    XcbScreen* data;
    int rem;
    int index;
};
struct XcbVoidCookie {
    unsigned int sequence;
};
struct XcbInternAtomReply {
    uint8_t response_type;
    uint8_t pad0;
    uint16_t sequence;
    uint32_t length;
    uint32_t atom;
};
struct XcbGetPropertyReply {
    uint8_t response_type;
    uint8_t format;
    uint16_t sequence;
    uint32_t length;
    uint32_t type;
    uint32_t bytes_after;
    uint32_t value_len;
    uint8_t pad0[12];
};

constexpr uint8_t kXcbPropModeReplace = 0;
constexpr uint32_t kXcbAtomAtom = 4;
constexpr uint32_t kXcbAtomResourceManager = 23;
constexpr uint32_t kXcbAtomString = 31;
constexpr uint32_t kXcbAtomWmHints = 35;

constexpr uint16_t kXcbWindowClassInputOutput = 1;
constexpr uint8_t kXcbVisualTrueColor = 4;
constexpr uint8_t kXcbColormapAllocNone = 0;
constexpr uint8_t kXcbImageFormatZPixmap = 2;

constexpr uint32_t kCwBackPixel = 2u;
constexpr uint32_t kCwBorderPixel = 8u;
constexpr uint32_t kCwOverrideRedirect = 512u;
constexpr uint32_t kCwEventMask = 2048u;
constexpr uint32_t kCwColormap = 8192u;

constexpr uint32_t kEvButtonPress = 4u;
constexpr uint32_t kEvLeaveWindow = 32u;
constexpr uint32_t kEvPointerMotion = 64u;
constexpr uint32_t kEvExposure = 32768u;

constexpr uint16_t kCfgX = 1u;
constexpr uint16_t kCfgY = 2u;
constexpr uint16_t kCfgW = 4u;
constexpr uint16_t kCfgH = 8u;
constexpr uint16_t kCfgStackMode = 64u;
constexpr uint32_t kStackAbove = 0u;

constexpr uint8_t kEvtButtonPress = 4u;
constexpr uint8_t kEvtMotionNotify = 6u;
constexpr uint8_t kEvtLeaveNotify = 8u;
constexpr uint8_t kEvtExpose = 12u;

} // namespace x11_wire
} // namespace ior

#endif // FCITX5_IOR_CUI_X11_WIRE_H_
