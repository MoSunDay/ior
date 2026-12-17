// Pure-functional Cua-aligned diagnostics, tool catalog introspection, and
// unified desktop state snapshot (`doctor`, `list-tools`, `describe`, `state`).
#include "ior_desktop_meta.h"
#include "ior_desktop_a11y.h"
#include "ior_desktop_input.h"
#include "ior_desktop_json.h"
#include "ior_desktop_vision.h"
#include "ior_desktop_wl.h"
#include "wlr_foreign_toplevel_v1.h"
#include "wlr_virtual_input_v1.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

namespace ior {
namespace {

struct WaylandCaps {
    bool connected = false;
    bool seat = false;
    bool foreignToplevel = false;
    bool virtualPointer = false;
    bool virtualKeyboard = false;
    bool xdgOutput = false;
    uint32_t toplevelVer = 0;
    uint32_t pointerVer = 0;
    uint32_t keyboardVer = 0;
    uint32_t xdgOutputVer = 0;
};

struct ToolDescriptor {
    const char* name;
    const char* category;
    const char* summary;
    const char* usage;
    const char* example;
};

const ToolDescriptor kTools[] = {
    {"doctor", "diagnostics", "Check Wayland protocols, screenshot/clipboard tools, AT-SPI2, and OpenCoder Env", "ior-desktop doctor [--json]", "ior-desktop doctor --json"},
    {"state", "perception", "Unified desktop snapshot: logical screen, active/open windows, optional screenshot/a11y", "ior-desktop state [--json] [--screenshot] [--grid] [--som] [--a11y]", "ior-desktop state --json --a11y"},
    {"list-tools", "introspection", "List all available Computer Use CLI tools", "ior-desktop list-tools [--json]", "ior-desktop list-tools --json"},
    {"describe", "introspection", "Describe arguments and examples for a specific tool", "ior-desktop describe <tool> [--json]", "ior-desktop describe batch --json"},
    {"screen", "perception", "Query logical desktop bounds, origin, and per-output scale", "ior-desktop screen [--json]", "ior-desktop screen --json"},
    {"windows", "window", "List open Wayland/XWayland toplevel windows and state flags", "ior-desktop windows [--json]", "ior-desktop windows --json"},
    {"focus", "window", "Unminimize and activate matching window to foreground UI", "ior-desktop focus <query>", "ior-desktop focus firefox"},
    {"minimize", "window", "Minimize matching window", "ior-desktop minimize <query>", "ior-desktop minimize firefox"},
    {"maximize", "window", "Maximize and activate matching window", "ior-desktop maximize <query>", "ior-desktop maximize firefox"},
    {"unmaximize", "window", "Restore maximized window", "ior-desktop unmaximize <query>", "ior-desktop unmaximize firefox"},
    {"fullscreen", "window", "Toggle/set fullscreen on matching window", "ior-desktop fullscreen <query>", "ior-desktop fullscreen firefox"},
    {"close", "window", "Close matching window", "ior-desktop close <query>", "ior-desktop close firefox"},
    {"launch", "app", "Launch GUI app detached under systemd --user and focus it", "ior-desktop launch [--wait <q>|--no-wait] <cmd> [args...]", "ior-desktop launch wechat"},
    {"open-url", "app", "Open URL in live visible desktop browser and focus it", "ior-desktop open-url [--browser firefox|chrome] <url>", "ior-desktop open-url --browser firefox https://github.com"},
    {"screenshot", "perception", "Capture 1:1 logical PNG with optional coordinate grid or SoM boxes", "ior-desktop screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]", "ior-desktop screenshot --grid --som"},
    {"see", "perception", "Capture annotated screenshot and analyze UI state/coordinates via multimodal VLM", "ior-desktop see [--no-grid] [--som] [--region x,y,w,h] [--model m] [--json] [question]", "ior-desktop see \"找到搜索框坐标\""},
    {"a11y", "accessibility", "Query Linux AT-SPI2 UI tree, find elements, or invoke background actions/text", "ior-desktop a11y <tree|find|act|set-text> [args...]", "ior-desktop a11y tree --interactive-only --json"},
    {"act", "accessibility", "Invoke cached AT-SPI element ref eN in background (no cursor warp)", "ior-desktop act <ref> [--action <name>] [--json]", "ior-desktop act e3"},
    {"move", "pointer", "Move pointer to logical (x, y)", "ior-desktop move <x> <y> [--json]", "ior-desktop move 960 640"},
    {"click", "pointer", "Click logical (x, y) or cached --ref eN (left/right/middle, single/multi)", "ior-desktop click [--button left|right|middle] [--double|--count N] [--ref eN | <x> <y>] [--json]", "ior-desktop click 960 482"},
    {"right-click", "pointer", "Right-click at logical (x, y)", "ior-desktop right-click <x> <y> [--json]", "ior-desktop right-click 960 482"},
    {"double-click", "pointer", "Double-click at logical (x, y)", "ior-desktop double-click <x> <y> [--json]", "ior-desktop double-click 960 482"},
    {"middle-click", "pointer", "Middle-click at logical (x, y)", "ior-desktop middle-click <x> <y> [--json]", "ior-desktop middle-click 960 482"},
    {"triple-click", "pointer", "Triple-click at logical (x, y) to select line/paragraph", "ior-desktop triple-click <x> <y> [--json]", "ior-desktop triple-click 960 482"},
    {"drag", "pointer", "Smooth click-and-drag / swipe from (x1,y1) to (x2,y2)", "ior-desktop drag <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS] [--json]", "ior-desktop drag 860 820 1060 820"},
    {"drag-path", "pointer", "Multi-waypoint smooth drag through x1,y1 x2,y2 [x3,y3 ...]", "ior-desktop drag-path <x1,y1> <x2,y2> [x3,y3 ...] [--steps N] [--duration-ms MS] [--json]", "ior-desktop drag-path 100,100 300,100 300,300"},
    {"scroll", "pointer", "Scroll up/down/left/right with optional target pointer position", "ior-desktop scroll <up|down|left|right> [steps] [--at x y] [--step-px N] [--json]", "ior-desktop scroll down 8 --at 960 640"},
    {"key", "keyboard", "Send key or modifier chord(s) via Wayland virtual keyboard", "ior-desktop key <combo> [combo2 ...] [--json]", "ior-desktop key ctrl+l"},
    {"hotkey", "keyboard", "Alias for `key` matching Cua hotkey semantics", "ior-desktop hotkey <combo> [combo2 ...] [--json]", "ior-desktop hotkey ctrl+shift+t"},
    {"type", "keyboard", "Type Unicode/ASCII text (IME-safe paste by default, --keys for raw keystrokes)", "ior-desktop type [--enter] [--paste|--keys] [--json] <text>", "ior-desktop type --enter \"hello 世界\""},
    {"clipboard", "clipboard", "Read or write Wayland clipboard text", "ior-desktop clipboard <get|set <text>>", "ior-desktop clipboard get"},
    {"batch", "orchestration", "Execute multi-step JSON action array in one persistent Wayland session (supports mouse_down/mouse_up/key_down/key_up)", "ior-desktop batch [--json] <json-array|@file|->", "ior-desktop batch '[{\"action\":\"key_down\",\"key\":\"ctrl\"},{\"action\":\"key\",\"key\":\"a\"},{\"action\":\"key_up\",\"key\":\"ctrl\"}]'"},
    {"wait", "orchestration", "Sleep bounded milliseconds between UI transitions", "ior-desktop wait <ms>", "ior-desktop wait 500"},
};

void onDocGlobal(void* data, wl_registry*, uint32_t, const char* iface, uint32_t ver) {
    auto* c = static_cast<WaylandCaps*>(data);
    if (std::strcmp(iface, wl_seat_interface.name) == 0) c->seat = true;
    else if (std::strcmp(iface, zwlr_foreign_toplevel_manager_v1_interface.name) == 0) {
        c->foreignToplevel = true;
        c->toplevelVer = ver;
    } else if (std::strcmp(iface, zwlr_virtual_pointer_manager_v1_interface.name) == 0) {
        c->virtualPointer = true;
        c->pointerVer = ver;
    } else if (std::strcmp(iface, zwp_virtual_keyboard_manager_v1_interface.name) == 0) {
        c->virtualKeyboard = true;
        c->keyboardVer = ver;
    } else if (std::strcmp(iface, zxdg_output_manager_v1_interface.name) == 0) {
        c->xdgOutput = true;
        c->xdgOutputVer = ver;
    }
}

void onDocRemove(void*, wl_registry*, uint32_t) {}

const wl_registry_listener kDocListener = {onDocGlobal, onDocRemove};

WaylandCaps probeWaylandCaps() {
    WaylandCaps caps;
    const std::string disp = detectWaylandDisplay();
    wl_display* d = wl_display_connect(disp.empty() ? nullptr : disp.c_str());
    if (d == nullptr) return caps;
    caps.connected = true;
    wl_registry* reg = wl_display_get_registry(d);
    wl_registry_add_listener(reg, &kDocListener, &caps);
    wl_display_roundtrip(d);
    wl_registry_destroy(reg);
    wl_display_disconnect(d);
    return caps;
}

bool fileExists(const std::string& p) {
    struct stat st {};
    return !p.empty() && ::stat(p.c_str(), &st) == 0;
}

bool detectAtspiSocket() {
    if (const char* rt = std::getenv("XDG_RUNTIME_DIR"); rt != nullptr && rt[0] != '\0') {
        if (fileExists(std::string(rt) + "/at-spi/bus_0")) return true;
    }
    const std::string fallback = "/run/user/" + std::to_string(::getuid()) + "/at-spi/bus_0";
    return fileExists(fallback);
}

std::string resolveEnvCliJsonPath() {
    const char* home = std::getenv("HOME");
    if (home == nullptr || home[0] == '\0') return {};
    return std::string(home) + "/.opencoder/envs/ior-desktop-ui/cli.json";
}

std::string resolveA11yScriptPath() {
    return findA11yHelperScript();
}

void printToolJson(const ToolDescriptor& t) {
    std::printf(
        "{\"name\":%s,\"category\":%s,\"summary\":%s,\"usage\":%s,\"example\":%s}",
        jsonQuote(t.name).c_str(), jsonQuote(t.category).c_str(),
        jsonQuote(t.summary).c_str(), jsonQuote(t.usage).c_str(),
        jsonQuote(t.example).c_str());
}

} // namespace

bool findExecutableOnPath(const std::string& bin) {
    if (bin.empty()) return false;
    if (bin.find('/') != std::string::npos) return ::access(bin.c_str(), X_OK) == 0;
    const char* pathEnv = std::getenv("PATH");
    if (pathEnv == nullptr) return false;
    const std::string pathStr(pathEnv);
    size_t start = 0;
    while (start <= pathStr.size()) {
        const size_t sep = pathStr.find(':', start);
        const std::string dir = (sep == std::string::npos)
                                    ? pathStr.substr(start)
                                    : pathStr.substr(start, sep - start);
        if (!dir.empty() && ::access((dir + "/" + bin).c_str(), X_OK) == 0) {
            return true;
        }
        if (sep == std::string::npos) break;
        start = sep + 1;
    }
    return false;
}

int cmdDoctor(int argc, char** argv) {
    const bool jsonOutput = hasFlag(argc, argv, "--json");
    const std::string wlDisp = detectWaylandDisplay();
    const WaylandCaps wl = probeWaylandCaps();
    DesktopScreen scr;
    const bool hasScreen = queryDesktopScreen(scr);
    const bool hasGrim = findExecutableOnPath("grim");
    const bool hasWlCopy = findExecutableOnPath("wl-copy");
    const bool hasWlPaste = findExecutableOnPath("wl-paste");
    const bool hasOpencoder = findExecutableOnPath("opencoder");
    const bool hasPython3 = findExecutableOnPath("python3");
    const bool hasAtspiBus = detectAtspiSocket();
    const std::string a11yScript = resolveA11yScriptPath();
    const std::string envCliPath = resolveEnvCliJsonPath();
    const bool hasEnvCli = fileExists(envCliPath);
    const bool ok = wl.connected && wl.seat && wl.foreignToplevel &&
                    wl.virtualPointer && wl.virtualKeyboard && hasScreen &&
                    hasGrim && hasWlCopy;

    if (jsonOutput) {
        std::printf(
            "{\"ok\":%s,\"wayland\":{\"display\":%s,\"connected\":%s,\"seat\":%s,"
            "\"foreign_toplevel\":%s,\"foreign_toplevel_ver\":%u,"
            "\"virtual_pointer\":%s,\"virtual_pointer_ver\":%u,"
            "\"virtual_keyboard\":%s,\"virtual_keyboard_ver\":%u,"
            "\"xdg_output\":%s,\"xdg_output_ver\":%u},"
            "\"screen\":{\"ok\":%s,\"width\":%d,\"height\":%d,\"origin_x\":%d,\"origin_y\":%d},"
            "\"tools\":{\"grim\":%s,\"wl_copy\":%s,\"wl_paste\":%s,\"opencoder\":%s,\"python3\":%s},"
            "\"accessibility\":{\"atspi_bus\":%s,\"helper_script\":%s},"
            "\"opencoder_env\":{\"name\":\"ior-desktop-ui\",\"cli_registered\":%s,\"cli_path\":%s}}\n",
            jsonBool(ok), jsonQuote(wlDisp).c_str(), jsonBool(wl.connected), jsonBool(wl.seat),
            jsonBool(wl.foreignToplevel), wl.toplevelVer,
            jsonBool(wl.virtualPointer), wl.pointerVer,
            jsonBool(wl.virtualKeyboard), wl.keyboardVer,
            jsonBool(wl.xdgOutput), wl.xdgOutputVer,
            jsonBool(hasScreen), scr.width, scr.height, scr.minX, scr.minY,
            jsonBool(hasGrim), jsonBool(hasWlCopy), jsonBool(hasWlPaste),
            jsonBool(hasOpencoder), jsonBool(hasPython3),
            jsonBool(hasAtspiBus), jsonQuote(a11yScript).c_str(),
            jsonBool(hasEnvCli), jsonQuote(envCliPath).c_str());
        return ok ? 0 : 1;
    }

    std::printf("status\t%s\n", ok ? "ok" : "degraded");
    std::printf("wayland\tdisplay=%s\tseat=%s\ttoplevel=v%u\tpointer=v%u\tkeyboard=v%u\txdg_output=v%u\n",
                wlDisp.c_str(), jsonBool(wl.seat), wl.toplevelVer, wl.pointerVer,
                wl.keyboardVer, wl.xdgOutputVer);
    std::printf("screen\t%dx%d\torigin=%d,%d\n", scr.width, scr.height, scr.minX, scr.minY);
    std::printf("tools\tgrim=%s\twl-copy=%s\twl-paste=%s\topencoder=%s\tpython3=%s\n",
                jsonBool(hasGrim), jsonBool(hasWlCopy), jsonBool(hasWlPaste),
                jsonBool(hasOpencoder), jsonBool(hasPython3));
    std::printf("a11y\tbus=%s\thelper=%s\n", jsonBool(hasAtspiBus),
                a11yScript.empty() ? "missing" : a11yScript.c_str());
    std::printf("opencoder_env\tior-desktop-ui\tcli_registered=%s\n", jsonBool(hasEnvCli));
    return ok ? 0 : 1;
}

int cmdListTools(int argc, char** argv) {
    const bool jsonOutput = hasFlag(argc, argv, "--json");
    const size_t count = sizeof(kTools) / sizeof(kTools[0]);
    if (jsonOutput) {
        std::printf("[");
        for (size_t i = 0; i < count; ++i) {
            if (i > 0) std::printf(",");
            printToolJson(kTools[i]);
        }
        std::printf("]\n");
        return 0;
    }
    for (size_t i = 0; i < count; ++i) {
        std::printf("%-14s\t%-13s\t%s\n", kTools[i].name, kTools[i].category, kTools[i].summary);
    }
    return 0;
}

int cmdDescribe(int argc, char** argv) {
    const bool jsonOutput = hasFlag(argc, argv, "--json");
    std::string target;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") != 0 && target.empty()) {
            target = toLowerAscii(argv[i]);
        }
    }
    if (target.empty()) {
        std::fprintf(stderr, "usage: ior-desktop describe <tool> [--json]\n");
        return 2;
    }
    for (const auto& t : kTools) {
        if (target == t.name) {
            if (jsonOutput) {
                printToolJson(t);
                std::printf("\n");
            } else {
                std::printf("name:     %s\ncategory: %s\nsummary:  %s\nusage:    %s\nexample:  %s\n",
                            t.name, t.category, t.summary, t.usage, t.example);
            }
            return 0;
        }
    }
    std::fprintf(stderr, "ior-desktop: unknown tool '%s'\n", target.c_str());
    return 1;
}

int cmdState(int argc, char** argv) {
    const bool jsonOutput = hasFlag(argc, argv, "--json");
    const bool wantShot = hasFlag(argc, argv, "--screenshot") || hasFlag(argc, argv, "--grid") ||
                          hasFlag(argc, argv, "--som");
    const bool wantGrid = hasFlag(argc, argv, "--grid");
    const bool wantSom = hasFlag(argc, argv, "--som");
    const bool wantA11y = hasFlag(argc, argv, "--a11y") || wantSom;
    DesktopScreen scr;
    const bool hasScr = queryDesktopScreen(scr);
    std::vector<WaylandWindowInfo> wins;
    queryWaylandWindows(wins);
    const WaylandWindowInfo* activeWin = nullptr;
    for (const auto& w : wins) {
        if (w.active) {
            activeWin = &w;
            break;
        }
    }
    std::string shotPath;
    int ox = 0, oy = 0, sw = 0, sh = 0;
    size_t somCount = 0;
    if (wantShot) {
        shotPath = makeTempDesktopPath("ior-state", ".png");
        RegionRect emptyRegion;
        if (!captureLogicalScreenshot(shotPath, wantGrid, false, emptyRegion, ox, oy, sw, sh)) {
            shotPath.clear();
        } else if (wantSom) {
            const auto boxes = queryA11ySomBoxes();
            somCount = boxes.size();
            drawSomBoxesOnPng(shotPath, boxes, ox, oy);
        }
    }
    const std::string a11yJson = (wantA11y && jsonOutput) ? queryA11yElementsJson(40) : "";
    const std::string a11yText = (wantA11y && !jsonOutput) ? queryA11yCompactSummary(30) : "";
    if (jsonOutput) {
        std::printf("{\"screen\":{\"ok\":%s,\"width\":%d,\"height\":%d,\"origin_x\":%d,\"origin_y\":%d},",
                    jsonBool(hasScr), scr.width, scr.height, scr.minX, scr.minY);
        if (activeWin != nullptr) {
            std::printf("\"active_window\":{\"app_id\":%s,\"title\":%s,\"flags\":%s},",
                        jsonQuote(activeWin->appId).c_str(),
                        jsonQuote(activeWin->title).c_str(),
                        jsonQuote(activeWin->flags).c_str());
        } else {
            std::printf("\"active_window\":null,");
        }
        std::printf("\"windows\":[");
        for (size_t i = 0; i < wins.size(); ++i) {
            if (i > 0) std::printf(",");
            std::printf("{\"app_id\":%s,\"title\":%s,\"flags\":%s,\"active\":%s,\"minimized\":%s,\"maximized\":%s}",
                        jsonQuote(wins[i].appId).c_str(), jsonQuote(wins[i].title).c_str(),
                        jsonQuote(wins[i].flags).c_str(), jsonBool(wins[i].active),
                        jsonBool(wins[i].minimized), jsonBool(wins[i].maximized));
        }
        std::printf("]");
        if (!shotPath.empty()) {
            std::printf(",\"screenshot\":{\"path\":%s,\"width\":%d,\"height\":%d,\"origin_x\":%d,\"origin_y\":%d,\"grid\":%s,\"som\":%s,\"som_boxes\":%zu}",
                        jsonQuote(shotPath).c_str(), sw, sh, ox, oy, jsonBool(wantGrid),
                        jsonBool(wantSom), somCount);
        }
        if (wantA11y) {
            std::printf(",\"elements\":%s", a11yJson.empty() ? "[]" : a11yJson.c_str());
        }
        std::printf("}\n");
        return 0;
    }
    std::printf("screen\t%dx%d\torigin=%d,%d\n", scr.width, scr.height, scr.minX, scr.minY);
    if (activeWin != nullptr) {
        std::printf("active\t%s\t%s\n", activeWin->appId.c_str(), activeWin->title.c_str());
    }
    for (const auto& w : wins) {
        std::printf("window\t%s\t%s\t%s\n", w.appId.c_str(), w.flags.c_str(), w.title.c_str());
    }
    if (!shotPath.empty()) {
        std::printf("screenshot\t%s\t%dx%d\tgrid=%s\tsom=%zu\n", shotPath.c_str(), sw, sh,
                    wantGrid ? "on" : "off", somCount);
    }
    if (!a11yText.empty()) {
        std::printf("%s", a11yText.c_str());
    }
    return 0;
}

} // namespace ior
