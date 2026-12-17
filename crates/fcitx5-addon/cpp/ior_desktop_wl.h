// Wayland `zwlr_foreign_toplevel_manager_v1` window inspection & control helpers.
#ifndef FCITX5_IOR_DESKTOP_WL_H_
#define FCITX5_IOR_DESKTOP_WL_H_

#include <string>
#include <vector>

namespace ior {

struct WaylandWindowInfo {
    std::string appId;
    std::string title;
    std::string flags;
    bool active = false;
    bool minimized = false;
    bool maximized = false;
    bool fullscreen = false;
};

std::string toLowerAscii(const std::string& s);
bool containsIgnoreCase(const std::string& haystack, const std::string& needle);
std::string detectWaylandDisplay();
std::string activeWaylandAppId();
std::string captureWaylandWindowsText();
bool queryWaylandWindows(std::vector<WaylandWindowInfo>& out);
bool isTerminalAppId(const std::string& appId);

// Lists all open Wayland/XWayland toplevel windows as TSV or JSON (`--json`).
int listWaylandWindows(bool jsonOutput = false);

// Applies `focus|minimize|maximize|unmaximize|fullscreen|close` to matching windows.
int applyWaylandWindowAction(const std::string& action, const std::string& query);

// Polls Wayland toplevels up to `maxWaitMs` for a window matching `query`,
// unminimizes and activates it to foreground, and prints `visible\t...`.
bool waitAndFocusWaylandWindow(const std::string& query, int maxWaitMs);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_WL_H_
