// Pure-functional keyboard & clipboard CLI commands (`key`, `type`, `clipboard`).
#include "ior_desktop_input.h"
#include "ior_desktop_json.h"
#include "ior_desktop_wl.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <sys/wait.h>
#include <unistd.h>

namespace ior {
namespace {

bool setClipboardText(const std::string& text) {
    int pipefd[2];
    if (::pipe(pipefd) != 0) return false;
    const pid_t pid = ::fork();
    if (pid == 0) {
        ::close(pipefd[1]);
        ::dup2(pipefd[0], STDIN_FILENO);
        ::close(pipefd[0]);
        const int devNull = ::open("/dev/null", O_WRONLY);
        if (devNull >= 0) {
            ::dup2(devNull, STDOUT_FILENO);
            ::dup2(devNull, STDERR_FILENO);
            ::close(devNull);
        }
        ::execlp("wl-copy", "wl-copy", nullptr);
        ::_exit(127);
    }
    ::close(pipefd[0]);
    if (pid < 0) {
        ::close(pipefd[1]);
        return false;
    }
    size_t off = 0;
    while (off < text.size()) {
        const ssize_t n = ::write(pipefd[1], text.data() + off, text.size() - off);
        if (n <= 0) break;
        off += static_cast<size_t>(n);
    }
    ::close(pipefd[1]);
    int status = 0;
    ::waitpid(pid, &status, 0);
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

int getClipboardText() {
    const pid_t pid = ::fork();
    if (pid == 0) {
        ::execlp("wl-paste", "wl-paste", "-n", nullptr);
        ::_exit(127);
    }
    if (pid < 0) return 1;
    int status = 0;
    ::waitpid(pid, &status, 0);
    return (WIFEXITED(status) && WEXITSTATUS(status) == 0) ? 0 : 1;
}

} // namespace

bool performTypeText(VirtualKeyboardState& s, const std::string& text,
                     TypeMode mode, bool enter, int delayMs,
                     bool& usedPasteOut) {
    const bool usePaste = (mode != TypeMode::KeysOnly);
    usedPasteOut = false;
    if (usePaste) {
        if (setClipboardText(text)) {
            sleepBriefMs(45);
            KeyCombo paste;
            paste.ctrl = true;
            paste.shift = isTerminalAppId(activeWaylandAppId());
            paste.keyName = "v";
            sendVirtualKeyCombo(s, paste);
            sleepBriefMs(45);
            usedPasteOut = true;
        } else if (mode == TypeMode::PasteOnly || !isPurePrintableAscii(text)) {
            std::fprintf(stderr, "ior-desktop: wl-copy failed for paste\n");
            return false;
        }
    }
    if (!usedPasteOut) {
        sendVirtualAsciiText(s, text, delayMs);
    }
    if (enter) {
        sleepBriefMs(30);
        KeyCombo ret;
        ret.keyName = "Return";
        sendVirtualKeyCombo(s, ret);
    }
    return true;
}

int cmdKey(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    std::vector<KeyCombo> combos;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        KeyCombo c;
        if (!parseKeyCombo(argv[i], c)) {
            std::fprintf(stderr, "ior-desktop: invalid key combo '%s'\n", argv[i]);
            return 2;
        }
        combos.push_back(c);
    }
    if (combos.empty()) {
        std::fprintf(stderr, "usage: ior-desktop key <combo> [combo2 ...] [--json]\n");
        return 2;
    }
    VirtualKeyboardState s;
    if (!openVirtualKeyboard(s)) return 1;
    for (size_t i = 0; i < combos.size(); ++i) {
        if (!sendVirtualKeyCombo(s, combos[i])) {
            closeVirtualKeyboard(s);
            return 1;
        }
        if (i + 1 < combos.size()) sleepBriefMs(35);
    }
    closeVirtualKeyboard(s);
    if (jsonOut) std::printf("{\"ok\":true,\"action\":\"key\",\"count\":%zu}\n", combos.size());
    else std::printf("key\tcount=%zu\n", combos.size());
    return 0;
}

int cmdType(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    bool enter = false;
    TypeMode mode = TypeMode::Auto;
    int delayMs = 12;
    std::string text;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (std::strcmp(argv[i], "--enter") == 0) {
            enter = true;
        } else if (std::strcmp(argv[i], "--paste") == 0) {
            mode = TypeMode::PasteOnly;
        } else if (std::strcmp(argv[i], "--keys") == 0) {
            mode = TypeMode::KeysOnly;
        } else if (std::strcmp(argv[i], "--delay-ms") == 0 && i + 1 < argc) {
            delayMs = std::atoi(argv[++i]);
            if (delayMs < 1 || delayMs > 500) delayMs = 12;
        } else if (std::strcmp(argv[i], "--") == 0 && i + 1 < argc) {
            for (int j = i + 1; j < argc; ++j) {
                if (!text.empty()) text.push_back(' ');
                text += argv[j];
            }
            break;
        } else {
            if (!text.empty()) text.push_back(' ');
            text += argv[i];
        }
    }
    if (text.empty()) {
        std::fprintf(stderr, "usage: ior-desktop type [--enter] [--paste|--keys] [--json] <text>\n");
        return 2;
    }
    VirtualKeyboardState s;
    if (!openVirtualKeyboard(s)) return 1;
    bool pasted = false;
    const bool ok = performTypeText(s, text, mode, enter, delayMs, pasted);
    closeVirtualKeyboard(s);
    if (!ok) return 1;
    if (jsonOut) {
        std::printf("{\"ok\":true,\"action\":\"type\",\"bytes\":%zu,\"mode\":%s,\"enter\":%s}\n",
                    text.size(), jsonQuote(pasted ? "paste" : "keys").c_str(), jsonBool(enter));
    } else {
        std::printf("typed\tbytes=%zu\tmode=%s\tenter=%s\n", text.size(),
                    pasted ? "paste" : "keys", enter ? "true" : "false");
    }
    return 0;
}

int cmdClipboard(int argc, char** argv) {
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop clipboard <get|set <text>>\n");
        return 2;
    }
    const std::string action = argv[2];
    if (action == "get") return getClipboardText();
    if (action == "set" && argc >= 4) {
        std::string text;
        for (int i = 3; i < argc; ++i) {
            if (!text.empty()) text.push_back(' ');
            text += argv[i];
        }
        return setClipboardText(text) ? 0 : 1;
    }
    std::fprintf(stderr, "usage: ior-desktop clipboard <get|set <text>>\n");
    return 2;
}

} // namespace ior
