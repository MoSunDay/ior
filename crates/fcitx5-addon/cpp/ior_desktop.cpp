// Pure-functional Linux desktop UI launcher & Wayland window CLI (`ior-desktop`).
// Launches GUI apps via `systemd-run --user --no-block --collect` so they run
// under `systemd --user` outside OpenCoder's process supervisor, and focuses
// them onto the live desktop via `zwlr_foreign_toplevel_manager_v1`.
#include "ior_desktop_input.h"
#include "ior_desktop_vision.h"
#include "ior_desktop_wl.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <linux/input-event-codes.h>
#include <string>
#include <sys/wait.h>
#include <unistd.h>
#include <vector>

namespace {

bool fileIsExecutable(const char* path) {
    return path != nullptr && ::access(path, X_OK) == 0;
}

int spawnDetachedSystemd(const std::vector<std::string>& appArgv) {
    if (appArgv.empty()) {
        return 1;
    }
    if (fileIsExecutable("/usr/bin/systemd-run") ||
        fileIsExecutable("/bin/systemd-run")) {
        std::vector<std::string> cmd = {
            "systemd-run", "--user", "--no-block", "--collect", "--quiet",
        };
        static const char* kPassEnv[] = {
            "WAYLAND_DISPLAY",      "DISPLAY",
            "XDG_RUNTIME_DIR",      "DBUS_SESSION_BUS_ADDRESS",
            "XDG_SESSION_TYPE",     "XDG_CURRENT_DESKTOP",
            "MOZ_ENABLE_WAYLAND",   "GDK_BACKEND",
            "QT_QPA_PLATFORMTHEME", "ELECTRON_OZONE_PLATFORM_HINT",
            "LANG",                 "LC_ALL",
        };
        for (const char* key : kPassEnv) {
            if (const char* val = std::getenv(key); val != nullptr && val[0] != '\0') {
                cmd.push_back(std::string("--setenv=") + key + "=" + val);
            }
        }
        cmd.push_back("--");
        cmd.insert(cmd.end(), appArgv.begin(), appArgv.end());

        std::vector<char*> cargs;
        cargs.reserve(cmd.size() + 1);
        for (auto& s : cmd) {
            cargs.push_back(s.data());
        }
        cargs.push_back(nullptr);

        const pid_t pid = ::fork();
        if (pid == 0) {
            ::execvp(cargs[0], cargs.data());
            ::_exit(127);
        }
        if (pid < 0) {
            return 1;
        }
        int status = 0;
        ::waitpid(pid, &status, 0);
        return (WIFEXITED(status) && WEXITSTATUS(status) == 0) ? 0 : 1;
    }

    // Fallback on non-systemd hosts: double-fork setsid.
    const pid_t pid = ::fork();
    if (pid == 0) {
        ::setsid();
        const pid_t grand = ::fork();
        if (grand == 0) {
            std::vector<char*> cargs;
            for (const auto& s : appArgv) {
                cargs.push_back(const_cast<char*>(s.c_str()));
            }
            cargs.push_back(nullptr);
            ::execvp(cargs[0], cargs.data());
            ::_exit(127);
        }
        ::_exit(0);
    }
    if (pid > 0) {
        ::waitpid(pid, nullptr, 0);
        return 0;
    }
    return 1;
}

std::string inferWaitQuery(const std::string& cmd) {
    const size_t slash = cmd.rfind('/');
    std::string base = (slash == std::string::npos) ? cmd : cmd.substr(slash + 1);
    base = ior::toLowerAscii(base);
    if (base.rfind("m0-", 0) == 0) {
        base = base.substr(3);
    }
    const std::string suffix = "-launch";
    if (base.size() > suffix.size() &&
        base.compare(base.size() - suffix.size(), suffix.size(), suffix) == 0) {
        base.resize(base.size() - suffix.size());
    }
    if (base == "google-chrome-stable" || base == "google-chrome") {
        return "chrome";
    }
    if (base == "xdg-open" || base == "sh" || base == "bash") {
        return "";
    }
    return base;
}

int cmdLaunch(int argc, char** argv) {
    std::string waitQuery;
    bool noWait = false;
    int idx = 2;
    while (idx < argc) {
        if (std::strcmp(argv[idx], "--wait") == 0 && idx + 1 < argc) {
            waitQuery = argv[idx + 1];
            idx += 2;
        } else if (std::strcmp(argv[idx], "--no-wait") == 0) {
            noWait = true;
            ++idx;
        } else if (std::strcmp(argv[idx], "--") == 0) {
            ++idx;
            break;
        } else {
            break;
        }
    }
    if (idx >= argc) {
        std::fprintf(
            stderr,
            "usage: ior-desktop launch [--wait <query> | --no-wait] <cmd> [args...]\n");
        return 2;
    }
    std::vector<std::string> appArgv;
    for (int i = idx; i < argc; ++i) {
        appArgv.emplace_back(argv[i]);
    }
    if (waitQuery.empty() && !noWait) {
        waitQuery = inferWaitQuery(appArgv[0]);
    }
    if (spawnDetachedSystemd(appArgv) != 0) {
        std::fprintf(stderr, "ior-desktop: failed to launch %s\n", appArgv[0].c_str());
        return 1;
    }
    if (!waitQuery.empty()) {
        ::usleep(400 * 1000);
        if (!ior::waitAndFocusWaylandWindow(waitQuery, 7000)) {
            std::printf("launched\t%s\t(window not yet matched)\n", appArgv[0].c_str());
        }
    } else {
        std::printf("launched\t%s\n", appArgv[0].c_str());
    }
    return 0;
}

int cmdOpenUrl(int argc, char** argv) {
    std::string browser;
    std::string url;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--browser") == 0 && i + 1 < argc) {
            browser = ior::toLowerAscii(argv[++i]);
        } else if (url.empty()) {
            url = argv[i];
        }
    }
    if (url.empty()) {
        std::fprintf(stderr,
                     "usage: ior-desktop open-url [--browser firefox|chrome] <url>\n");
        return 2;
    }
    std::vector<std::string> appArgv;
    std::string waitQuery;
    if (browser == "firefox") {
        appArgv.push_back(fileIsExecutable("/usr/local/bin/m0-firefox-launch")
                              ? "/usr/local/bin/m0-firefox-launch"
                              : "firefox");
        appArgv.push_back(url);
        waitQuery = "firefox";
    } else if (browser == "chrome" || browser == "google-chrome") {
        appArgv.push_back(fileIsExecutable("/usr/local/bin/m0-chrome-launch")
                              ? "/usr/local/bin/m0-chrome-launch"
                              : "google-chrome");
        appArgv.push_back(url);
        waitQuery = "chrome";
    } else {
        appArgv.push_back("xdg-open");
        appArgv.push_back(url);
    }
    if (spawnDetachedSystemd(appArgv) != 0) {
        std::fprintf(stderr, "ior-desktop: failed to open %s\n", url.c_str());
        return 1;
    }
    if (!waitQuery.empty()) {
        ::usleep(600 * 1000);
        if (!ior::waitAndFocusWaylandWindow(waitQuery, 7000)) {
            std::printf("launched\t%s\t%s\n", appArgv[0].c_str(), url.c_str());
        }
    } else {
        std::printf("launched\t%s\t%s\n", appArgv[0].c_str(), url.c_str());
    }
    return 0;
}

int cmdWait(int argc, char** argv) {
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop wait <ms>\n");
        return 2;
    }
    const int ms = std::atoi(argv[2]);
    if (ms < 0 || ms > 60000) {
        std::fprintf(stderr, "ior-desktop: wait ms must be 0..60000\n");
        return 2;
    }
    if (ms > 0) {
        ::usleep(static_cast<useconds_t>(ms) * 1000U);
    }
    std::printf("waited\t%dms\n", ms);
    return 0;
}

void printUsage(FILE* out) {
    std::fprintf(
        out,
        "usage: ior-desktop <subcommand> [args...]\n"
        "  Window & App:\n"
        "    windows | focus|minimize|maximize|unmaximize|fullscreen|close <query>\n"
        "    launch [--wait <q>|--no-wait] <cmd> [args...]\n"
        "    open-url [--browser firefox|chrome] <url>\n"
        "  Computer Use (Wayland native):\n"
        "    screen\n"
        "    move <x> <y>\n"
        "    click [--button left|right|middle] [--double|--count N] <x> <y>\n"
        "    right-click <x> <y> | double-click <x> <y>\n"
        "    drag|swipe <x1> <y1> <x2> <y2> [--steps N] [--duration-ms MS]\n"
        "    scroll <up|down|left|right> [steps] [--at x y] [--step-px N]\n"
        "    key <combo> [combo2 ...]   (e.g. Return, Escape, ctrl+l, alt+Left)\n"
        "    type [--enter] [--paste|--keys] <text>\n"
        "    clipboard <get|set <text>>\n"
        "    wait <ms>\n"
        "  Vision & Screenshot:\n"
        "    screenshot [--grid] [--region x,y,w,h] [--out path]\n"
        "    see [--no-grid] [--region x,y,w,h] [--image path] [--model m] [--keep-image] [question]\n");
}

} // namespace

int main(int argc, char** argv) {
    if (argc < 2) {
        printUsage(stderr);
        return 2;
    }
    const std::string sub = argv[1];
    if (sub == "help" || sub == "--help" || sub == "-h") {
        printUsage(stdout);
        return 0;
    }
    if (sub == "windows") {
        return ior::listWaylandWindows();
    }
    if (sub == "focus" || sub == "minimize" || sub == "maximize" ||
        sub == "unmaximize" || sub == "fullscreen" || sub == "close") {
        if (argc < 3) {
            std::fprintf(stderr, "usage: ior-desktop %s <app_id_or_title_substr>\n",
                         sub.c_str());
            return 2;
        }
        return ior::applyWaylandWindowAction(sub, argv[2]);
    }
    if (sub == "launch") {
        return cmdLaunch(argc, argv);
    }
    if (sub == "open-url") {
        return cmdOpenUrl(argc, argv);
    }
    if (sub == "screen") {
        return ior::cmdScreen();
    }
    if (sub == "move") {
        return ior::cmdMove(argc, argv);
    }
    if (sub == "click") {
        return ior::cmdClick(argc, argv, BTN_LEFT, 1);
    }
    if (sub == "right-click") {
        return ior::cmdClick(argc, argv, BTN_RIGHT, 1);
    }
    if (sub == "double-click") {
        return ior::cmdClick(argc, argv, BTN_LEFT, 2);
    }
    if (sub == "drag" || sub == "swipe") {
        return ior::cmdDrag(argc, argv);
    }
    if (sub == "scroll") {
        return ior::cmdScroll(argc, argv);
    }
    if (sub == "key") {
        return ior::cmdKey(argc, argv);
    }
    if (sub == "type") {
        return ior::cmdType(argc, argv);
    }
    if (sub == "clipboard") {
        return ior::cmdClipboard(argc, argv);
    }
    if (sub == "screenshot") {
        return ior::cmdScreenshot(argc, argv);
    }
    if (sub == "see") {
        return ior::cmdSee(argc, argv);
    }
    if (sub == "wait") {
        return cmdWait(argc, argv);
    }
    std::fprintf(stderr, "ior-desktop: unknown subcommand '%s'\n", sub.c_str());
    return 2;
}
