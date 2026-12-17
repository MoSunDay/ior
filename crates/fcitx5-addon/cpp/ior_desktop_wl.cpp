// Wayland `zwlr_foreign_toplevel_manager_v1` window listing & foreground focus.
#include "ior_desktop_wl.h"
#include "ior_desktop_json.h"
#include "wlr_foreign_toplevel_v1.h"

#include <cctype>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dirent.h>
#include <string>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

namespace ior {
namespace {

struct ToplevelInfo {
    zwlr_foreign_toplevel_handle_v1* handle = nullptr;
    std::string appId;
    std::string title;
    bool maximized = false;
    bool minimized = false;
    bool activated = false;
    bool fullscreen = false;
    bool closed = false;
};

struct WaylandSession {
    wl_display* display = nullptr;
    wl_registry* registry = nullptr;
    wl_seat* seat = nullptr;
    zwlr_foreign_toplevel_manager_v1* manager = nullptr;
    std::vector<ToplevelInfo*> toplevels;
};

void onTitle(void* data, zwlr_foreign_toplevel_handle_v1*, const char* title) {
    static_cast<ToplevelInfo*>(data)->title = title ? title : "";
}

void onAppId(void* data, zwlr_foreign_toplevel_handle_v1*, const char* appId) {
    static_cast<ToplevelInfo*>(data)->appId = appId ? appId : "";
}

void onOutputEnter(void*, zwlr_foreign_toplevel_handle_v1*, wl_output*) {}
void onOutputLeave(void*, zwlr_foreign_toplevel_handle_v1*, wl_output*) {}

void onState(void* data, zwlr_foreign_toplevel_handle_v1*, wl_array* states) {
    auto* info = static_cast<ToplevelInfo*>(data);
    info->maximized = false;
    info->minimized = false;
    info->activated = false;
    info->fullscreen = false;
    if (states == nullptr) {
        return;
    }
    const auto* ptr = static_cast<const uint32_t*>(states->data);
    const size_t count = states->size / sizeof(uint32_t);
    for (size_t i = 0; i < count; ++i) {
        if (ptr[i] == ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_MAXIMIZED) {
            info->maximized = true;
        } else if (ptr[i] == ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_MINIMIZED) {
            info->minimized = true;
        } else if (ptr[i] == ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_ACTIVATED) {
            info->activated = true;
        } else if (ptr[i] == ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_FULLSCREEN) {
            info->fullscreen = true;
        }
    }
}

void onDone(void*, zwlr_foreign_toplevel_handle_v1*) {}

void onClosed(void* data, zwlr_foreign_toplevel_handle_v1*) {
    static_cast<ToplevelInfo*>(data)->closed = true;
}

void onParent(void*, zwlr_foreign_toplevel_handle_v1*,
              zwlr_foreign_toplevel_handle_v1*) {}

const zwlr_foreign_toplevel_handle_v1_listener kHandleListener = {
    onTitle, onAppId, onOutputEnter, onOutputLeave,
    onState, onDone,  onClosed,      onParent,
};

void onManagerToplevel(void* data, zwlr_foreign_toplevel_manager_v1*,
                       zwlr_foreign_toplevel_handle_v1* handle) {
    auto* sess = static_cast<WaylandSession*>(data);
    auto* info = new ToplevelInfo();
    info->handle = handle;
    zwlr_foreign_toplevel_handle_v1_add_listener(handle, &kHandleListener, info);
    sess->toplevels.push_back(info);
}

void onManagerFinished(void*, zwlr_foreign_toplevel_manager_v1*) {}

const zwlr_foreign_toplevel_manager_v1_listener kManagerListener = {
    onManagerToplevel,
    onManagerFinished,
};

void onRegistryGlobal(void* data, wl_registry* reg, uint32_t name,
                      const char* iface, uint32_t version) {
    auto* sess = static_cast<WaylandSession*>(data);
    if (std::strcmp(iface, wl_seat_interface.name) == 0 && sess->seat == nullptr) {
        sess->seat = static_cast<wl_seat*>(
            wl_registry_bind(reg, name, &wl_seat_interface, 1));
    } else if (std::strcmp(iface, zwlr_foreign_toplevel_manager_v1_interface.name) == 0 &&
               sess->manager == nullptr) {
        const uint32_t bindVer = version < 3 ? version : 3;
        sess->manager = static_cast<zwlr_foreign_toplevel_manager_v1*>(
            wl_registry_bind(reg, name,
                             &zwlr_foreign_toplevel_manager_v1_interface, bindVer));
        zwlr_foreign_toplevel_manager_v1_add_listener(sess->manager,
                                                      &kManagerListener, sess);
    }
}

void onRegistryRemove(void*, wl_registry*, uint32_t) {}

const wl_registry_listener kRegistryListener = {
    onRegistryGlobal,
    onRegistryRemove,
};

bool connectWayland(WaylandSession& sess) {
    const std::string disp = detectWaylandDisplay();
    sess.display = wl_display_connect(disp.empty() ? nullptr : disp.c_str());
    if (sess.display == nullptr) {
        return false;
    }
    sess.registry = wl_display_get_registry(sess.display);
    wl_registry_add_listener(sess.registry, &kRegistryListener, &sess);
    wl_display_roundtrip(sess.display);
    if (sess.manager != nullptr) {
        wl_display_roundtrip(sess.display);
    }
    return sess.manager != nullptr;
}

void disconnectWayland(WaylandSession& sess) {
    for (ToplevelInfo* info : sess.toplevels) {
        if (info->handle != nullptr) {
            zwlr_foreign_toplevel_handle_v1_destroy(info->handle);
        }
        delete info;
    }
    sess.toplevels.clear();
    if (sess.manager != nullptr) {
        zwlr_foreign_toplevel_manager_v1_stop(sess.manager);
        zwlr_foreign_toplevel_manager_v1_destroy(sess.manager);
        sess.manager = nullptr;
    }
    if (sess.seat != nullptr) {
        wl_seat_destroy(sess.seat);
        sess.seat = nullptr;
    }
    if (sess.registry != nullptr) {
        wl_registry_destroy(sess.registry);
        sess.registry = nullptr;
    }
    if (sess.display != nullptr) {
        wl_display_disconnect(sess.display);
        sess.display = nullptr;
    }
}

std::string formatStateFlags(const ToplevelInfo& info) {
    std::string flags;
    auto add = [&](const char* f) {
        if (!flags.empty()) {
            flags.push_back(',');
        }
        flags += f;
    };
    if (info.activated) {
        add("active");
    }
    if (info.minimized) {
        add("minimized");
    }
    if (info.maximized) {
        add("maximized");
    }
    if (info.fullscreen) {
        add("fullscreen");
    }
    return flags.empty() ? "normal" : flags;
}

std::vector<ToplevelInfo*> matchToplevels(const WaylandSession& sess,
                                          const std::string& query) {
    std::vector<ToplevelInfo*> hits;
    for (ToplevelInfo* info : sess.toplevels) {
        if (!info->closed && (containsIgnoreCase(info->appId, query) ||
                              containsIgnoreCase(info->title, query))) {
            hits.push_back(info);
        }
    }
    return hits;
}

void focusToplevel(WaylandSession& sess, ToplevelInfo* info) {
    if (info->minimized) {
        zwlr_foreign_toplevel_handle_v1_unset_minimized(info->handle);
    }
    if (sess.seat != nullptr) {
        zwlr_foreign_toplevel_handle_v1_activate(info->handle, sess.seat);
    }
}

} // namespace

std::string toLowerAscii(const std::string& s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

bool containsIgnoreCase(const std::string& haystack, const std::string& needle) {
    if (needle.empty()) {
        return true;
    }
    return toLowerAscii(haystack).find(toLowerAscii(needle)) != std::string::npos;
}

std::string detectWaylandDisplay() {
    if (const char* env = std::getenv("WAYLAND_DISPLAY");
        env != nullptr && env[0] != '\0') {
        return env;
    }
    const char* rt = std::getenv("XDG_RUNTIME_DIR");
    std::string dir = (rt != nullptr && rt[0] != '\0')
                          ? std::string(rt)
                          : ("/run/user/" + std::to_string(::getuid()));
    DIR* dp = ::opendir(dir.c_str());
    if (dp == nullptr) {
        return {};
    }
    std::string found;
    while (struct dirent* ent = ::readdir(dp)) {
        const std::string name = ent->d_name;
        if (name.rfind("wayland-", 0) == 0 && name.find(".lock") == std::string::npos) {
            struct stat st {};
            if (::stat((dir + "/" + name).c_str(), &st) == 0 && S_ISSOCK(st.st_mode)) {
                found = name;
                break;
            }
        }
    }
    ::closedir(dp);
    return found;
}

std::string activeWaylandAppId() {
    WaylandSession sess;
    if (!connectWayland(sess)) {
        disconnectWayland(sess);
        return {};
    }
    std::string active;
    for (const ToplevelInfo* info : sess.toplevels) {
        if (!info->closed && info->activated) {
            active = info->appId;
            break;
        }
    }
    disconnectWayland(sess);
    return active;
}

std::string captureWaylandWindowsText() {
    WaylandSession sess;
    if (!connectWayland(sess)) {
        disconnectWayland(sess);
        return {};
    }
    std::string out;
    for (const ToplevelInfo* info : sess.toplevels) {
        if (!info->closed) {
            out += info->appId + "\t" + formatStateFlags(*info) + "\t" + info->title + "\n";
        }
    }
    disconnectWayland(sess);
    return out;
}

bool isTerminalAppId(const std::string& appId) {
    const std::string low = toLowerAscii(appId);
    static const char* kTerms[] = {
        "terminator", "kitty", "alacritty", "foot", "wezterm",
        "gnome-terminal", "konsole", "xterm", "xfce4-terminal", "tilix", "urxvt",
    };
    for (const char* t : kTerms) {
        if (low.find(t) != std::string::npos) {
            return true;
        }
    }
    return false;
}

bool queryWaylandWindows(std::vector<WaylandWindowInfo>& out) {
    out.clear();
    WaylandSession sess;
    if (!connectWayland(sess)) {
        disconnectWayland(sess);
        return false;
    }
    for (const ToplevelInfo* info : sess.toplevels) {
        if (!info->closed) {
            WaylandWindowInfo w;
            w.appId = info->appId;
            w.title = info->title;
            w.flags = formatStateFlags(*info);
            w.active = info->activated;
            w.minimized = info->minimized;
            w.maximized = info->maximized;
            w.fullscreen = info->fullscreen;
            out.push_back(std::move(w));
        }
    }
    disconnectWayland(sess);
    return true;
}

int listWaylandWindows(bool jsonOutput) {
    std::vector<WaylandWindowInfo> wins;
    if (!queryWaylandWindows(wins)) {
        std::fprintf(stderr, "ior-desktop: Wayland foreign-toplevel unavailable\n");
        return 1;
    }
    if (jsonOutput) {
        std::printf("[");
        for (size_t i = 0; i < wins.size(); ++i) {
            const auto& w = wins[i];
            if (i > 0) std::printf(",");
            std::printf(
                "{\"app_id\":%s,\"title\":%s,\"flags\":%s,\"active\":%s,"
                "\"minimized\":%s,\"maximized\":%s,\"fullscreen\":%s}",
                jsonQuote(w.appId).c_str(), jsonQuote(w.title).c_str(),
                jsonQuote(w.flags).c_str(), jsonBool(w.active),
                jsonBool(w.minimized), jsonBool(w.maximized),
                jsonBool(w.fullscreen));
        }
        std::printf("]\n");
        return 0;
    }
    for (const auto& w : wins) {
        std::printf("%s\t%s\t%s\n", w.appId.c_str(), w.flags.c_str(),
                    w.title.c_str());
    }
    return 0;
}

int applyWaylandWindowAction(const std::string& action, const std::string& query) {
    WaylandSession sess;
    if (!connectWayland(sess)) {
        std::fprintf(stderr, "ior-desktop: Wayland foreign-toplevel unavailable\n");
        disconnectWayland(sess);
        return 1;
    }
    auto hits = matchToplevels(sess, query);
    if (hits.empty()) {
        std::fprintf(stderr, "ior-desktop: no window matching '%s'\n", query.c_str());
        disconnectWayland(sess);
        return 1;
    }
    for (ToplevelInfo* info : hits) {
        if (action == "focus") {
            focusToplevel(sess, info);
        } else if (action == "minimize") {
            zwlr_foreign_toplevel_handle_v1_set_minimized(info->handle);
        } else if (action == "maximize") {
            focusToplevel(sess, info);
            zwlr_foreign_toplevel_handle_v1_set_maximized(info->handle);
        } else if (action == "unmaximize") {
            zwlr_foreign_toplevel_handle_v1_unset_maximized(info->handle);
        } else if (action == "fullscreen") {
            zwlr_foreign_toplevel_handle_v1_set_fullscreen(info->handle, nullptr);
        } else if (action == "close") {
            zwlr_foreign_toplevel_handle_v1_close(info->handle);
        }
        std::printf("%s\t%s\t%s\n", action.c_str(), info->appId.c_str(),
                    info->title.c_str());
    }
    wl_display_flush(sess.display);
    wl_display_roundtrip(sess.display);
    disconnectWayland(sess);
    return 0;
}

bool waitAndFocusWaylandWindow(const std::string& query, int maxWaitMs) {
    const int stepMs = 200;
    for (int elapsed = 0; elapsed <= maxWaitMs; elapsed += stepMs) {
        WaylandSession sess;
        if (connectWayland(sess)) {
            auto hits = matchToplevels(sess, query);
            if (!hits.empty()) {
                for (ToplevelInfo* info : hits) {
                    focusToplevel(sess, info);
                    std::printf("visible\t%s\t%s\n", info->appId.c_str(),
                                info->title.c_str());
                }
                wl_display_flush(sess.display);
                wl_display_roundtrip(sess.display);
                disconnectWayland(sess);
                return true;
            }
        }
        disconnectWayland(sess);
        ::usleep(static_cast<useconds_t>(stepMs * 1000));
    }
    return false;
}

} // namespace ior
