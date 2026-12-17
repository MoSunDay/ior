// Pure-functional C++ bridge to `/usr/share/ior/ior_desktop_a11y.py`.
#include "ior_desktop_a11y.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <sstream>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

namespace ior {
namespace {

bool fileReadable(const std::string& path) {
    struct stat st {};
    return !path.empty() && ::stat(path.c_str(), &st) == 0 && S_ISREG(st.st_mode);
}

int execHelperPassthrough(const std::vector<std::string>& args) {
    const std::string script = findA11yHelperScript();
    if (script.empty()) {
        std::fprintf(stderr, "ior-desktop: AT-SPI2 helper ior_desktop_a11y.py not found\n");
        return 1;
    }
    const pid_t pid = ::fork();
    if (pid == 0) {
        std::vector<char*> cargs;
        std::string py = "python3";
        cargs.push_back(py.data());
        cargs.push_back(const_cast<char*>(script.c_str()));
        for (const auto& a : args) cargs.push_back(const_cast<char*>(a.c_str()));
        cargs.push_back(nullptr);
        ::execvp(cargs[0], cargs.data());
        ::_exit(127);
    }
    if (pid < 0) return 1;
    int status = 0;
    ::waitpid(pid, &status, 0);
    return WIFEXITED(status) ? WEXITSTATUS(status) : 1;
}

bool execHelperCapture(const std::vector<std::string>& args, std::string& outStdout) {
    outStdout.clear();
    const std::string script = findA11yHelperScript();
    if (script.empty()) return false;
    int pipefd[2];
    if (::pipe(pipefd) != 0) return false;
    const pid_t pid = ::fork();
    if (pid == 0) {
        ::close(pipefd[0]);
        ::dup2(pipefd[1], STDOUT_FILENO);
        ::close(pipefd[1]);
        const int devNull = ::open("/dev/null", O_WRONLY);
        if (devNull >= 0) {
            ::dup2(devNull, STDERR_FILENO);
            ::close(devNull);
        }
        std::vector<char*> cargs;
        std::string py = "python3";
        cargs.push_back(py.data());
        cargs.push_back(const_cast<char*>(script.c_str()));
        for (const auto& a : args) cargs.push_back(const_cast<char*>(a.c_str()));
        cargs.push_back(nullptr);
        ::execvp(cargs[0], cargs.data());
        ::_exit(127);
    }
    ::close(pipefd[1]);
    if (pid < 0) {
        ::close(pipefd[0]);
        return false;
    }
    char buf[4096];
    ssize_t n = 0;
    while ((n = ::read(pipefd[0], buf, sizeof(buf))) > 0) {
        outStdout.append(buf, static_cast<size_t>(n));
    }
    ::close(pipefd[0]);
    int status = 0;
    ::waitpid(pid, &status, 0);
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

std::vector<std::string> splitTab(const std::string& line) {
    std::vector<std::string> parts;
    size_t start = 0;
    while (start <= line.size()) {
        const size_t pos = line.find('\t', start);
        if (pos == std::string::npos) {
            parts.push_back(line.substr(start));
            break;
        }
        parts.push_back(line.substr(start, pos - start));
        start = pos + 1;
    }
    return parts;
}

} // namespace

std::string findA11yHelperScript() {
    if (const char* env = std::getenv("IOR_DESKTOP_A11Y_SCRIPT");
        env != nullptr && fileReadable(env)) {
        return env;
    }
    if (fileReadable("/usr/share/ior/ior_desktop_a11y.py")) {
        return "/usr/share/ior/ior_desktop_a11y.py";
    }
    if (fileReadable("scripts/ior_desktop_a11y.py")) {
        return "scripts/ior_desktop_a11y.py";
    }
    char exeBuf[4096];
    const ssize_t n = ::readlink("/proc/self/exe", exeBuf, sizeof(exeBuf) - 1);
    if (n > 0) {
        exeBuf[n] = '\0';
        std::string exePath(exeBuf);
        const size_t slash = exePath.rfind('/');
        if (slash != std::string::npos) {
            const std::string devCandidate = exePath.substr(0, slash) + "/../scripts/ior_desktop_a11y.py";
            if (fileReadable(devCandidate)) return devCandidate;
        }
    }
    return {};
}

int cmdA11y(int argc, char** argv) {
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop a11y <tree|find|act|set-text> [args...]\n");
        return 2;
    }
    std::vector<std::string> args;
    for (int i = 2; i < argc; ++i) args.emplace_back(argv[i]);
    return execHelperPassthrough(args);
}

int cmdAct(int argc, char** argv) {
    if (argc < 3) {
        std::fprintf(stderr, "usage: ior-desktop act <ref> [--action <name>] [--json]\n");
        return 2;
    }
    std::vector<std::string> args = {"act"};
    for (int i = 2; i < argc; ++i) args.emplace_back(argv[i]);
    return execHelperPassthrough(args);
}

bool invokeA11yAct(const std::string& ref, const std::string& actionName, bool quiet) {
    std::vector<std::string> args = {"act", ref};
    if (!actionName.empty()) {
        args.push_back("--action");
        args.push_back(actionName);
    }
    if (quiet) {
        std::string ignored;
        return execHelperCapture(args, ignored);
    }
    return execHelperPassthrough(args) == 0;
}

bool resolveCachedElementRef(const std::string& ref, CachedElementRef& out) {
    std::string raw;
    if (!execHelperCapture({"resolve-ref", ref}, raw)) return false;
    const size_t nl = raw.find('\n');
    const std::string line = (nl == std::string::npos) ? raw : raw.substr(0, nl);
    const auto cols = splitTab(line);
    if (cols.size() < 6 || cols[0] != "found") return false;
    out.ref = cols[1];
    out.coordsSpace = cols[2];
    out.centerX = std::atoi(cols[3].c_str());
    out.centerY = std::atoi(cols[4].c_str());
    out.hasAction = (cols[5] == "1");
    return true;
}

std::vector<SomBox> queryA11ySomBoxes() {
    std::vector<SomBox> boxes;
    std::string raw;
    if (!execHelperCapture({"som-boxes", "--max-nodes", "60"}, raw)) return boxes;
    std::istringstream ss(raw);
    std::string line;
    while (std::getline(ss, line)) {
        if (line.empty()) continue;
        const auto cols = splitTab(line);
        if (cols.size() < 7) continue;
        SomBox b;
        b.ref = cols[0];
        b.x = std::atoi(cols[1].c_str());
        b.y = std::atoi(cols[2].c_str());
        b.w = std::atoi(cols[3].c_str());
        b.h = std::atoi(cols[4].c_str());
        b.role = cols[5];
        b.label = cols[6];
        boxes.push_back(std::move(b));
    }
    return boxes;
}

std::string queryA11yCompactSummary(int maxNodes) {
    std::string raw;
    if (!execHelperCapture(
            {"tree", "--interactive-only", "--max-nodes", std::to_string(maxNodes)}, raw)) {
        return {};
    }
    return raw;
}

std::string queryA11yElementsJson(int maxNodes) {
    std::string raw;
    if (!execHelperCapture({"tree", "--interactive-only", "--max-nodes",
                            std::to_string(maxNodes), "--json"},
                           raw)) {
        return {};
    }
    // Extract the `"elements": [...]` array payload or return full object.
    const size_t pos = raw.find("\"elements\":");
    if (pos == std::string::npos) return {};
    const size_t arrStart = raw.find('[', pos);
    const size_t arrEnd = raw.rfind(']');
    if (arrStart == std::string::npos || arrEnd == std::string::npos || arrEnd < arrStart) {
        return {};
    }
    return raw.substr(arrStart, arrEnd - arrStart + 1);
}

} // namespace ior
