// Pure-functional multimodal vision analysis (`ior-desktop see`):
// captures a logical-coordinate annotated screenshot and asks the configured
// multimodal model (via `opencoder run --image`) to understand the UI state
// and return clickable `(x, y)` coordinates, then cleans up temp artifacts.
#include "ior_desktop_vision.h"
#include "ior_desktop_json.h"
#include "ior_desktop_wl.h"

#include <cctype>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <poll.h>
#include <sys/wait.h>
#include <unistd.h>
#include <vector>

namespace ior {
namespace {

bool runSimpleQuiet(const std::vector<std::string>& argv) {
    const pid_t pid = ::fork();
    if (pid == 0) {
        const int devNull = ::open("/dev/null", O_WRONLY);
        if (devNull >= 0) {
            ::dup2(devNull, STDOUT_FILENO);
            ::dup2(devNull, STDERR_FILENO);
            ::close(devNull);
        }
        std::vector<char*> cargs;
        for (const auto& s : argv) cargs.push_back(const_cast<char*>(s.c_str()));
        cargs.push_back(nullptr);
        ::execvp(cargs[0], cargs.data());
        ::_exit(127);
    }
    if (pid < 0) return false;
    int status = 0;
    ::waitpid(pid, &status, 0);
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

bool runExecCapture(const std::vector<std::string>& argv, std::string& outStdout,
                    std::string& outStderr, int& exitCode) {
    int outPipe[2], errPipe[2];
    if (::pipe(outPipe) != 0) return false;
    if (::pipe(errPipe) != 0) {
        ::close(outPipe[0]);
        ::close(outPipe[1]);
        return false;
    }
    const pid_t pid = ::fork();
    if (pid == 0) {
        ::close(outPipe[0]);
        ::close(errPipe[0]);
        ::dup2(outPipe[1], STDOUT_FILENO);
        ::dup2(errPipe[1], STDERR_FILENO);
        ::close(outPipe[1]);
        ::close(errPipe[1]);
        const int devNull = ::open("/dev/null", O_RDONLY);
        if (devNull >= 0) {
            ::dup2(devNull, STDIN_FILENO);
            ::close(devNull);
        }
        ::setenv("NO_COLOR", "1", 1);
        std::vector<char*> cargs;
        for (const auto& s : argv) cargs.push_back(const_cast<char*>(s.c_str()));
        cargs.push_back(nullptr);
        ::execvp(cargs[0], cargs.data());
        ::_exit(127);
    }
    ::close(outPipe[1]);
    ::close(errPipe[1]);
    if (pid < 0) {
        ::close(outPipe[0]);
        ::close(errPipe[0]);
        return false;
    }
    struct pollfd fds[2] = {{outPipe[0], POLLIN, 0}, {errPipe[0], POLLIN, 0}};
    int openCount = 2;
    char buf[4096];
    while (openCount > 0) {
        if (::poll(fds, 2, 500) <= 0) continue;
        for (int i = 0; i < 2; ++i) {
            if (fds[i].fd < 0 || (fds[i].revents & (POLLIN | POLLHUP | POLLERR)) == 0) {
                continue;
            }
            const ssize_t n = ::read(fds[i].fd, buf, sizeof(buf));
            if (n > 0) {
                (i == 0 ? outStdout : outStderr).append(buf, static_cast<size_t>(n));
            } else {
                ::close(fds[i].fd);
                fds[i].fd = -1;
                --openCount;
            }
        }
    }
    int status = 0;
    ::waitpid(pid, &status, 0);
    exitCode = WIFEXITED(status) ? WEXITSTATUS(status) : 1;
    return true;
}

bool writePrivateFile(const std::string& path, const std::string& content) {
    const int fd = ::open(path.c_str(), O_WRONLY | O_CREAT | O_EXCL, 0600);
    if (fd < 0) return false;
    size_t off = 0;
    while (off < content.size()) {
        const ssize_t n = ::write(fd, content.data() + off, content.size() - off);
        if (n <= 0) {
            ::close(fd);
            ::unlink(path.c_str());
            return false;
        }
        off += static_cast<size_t>(n);
    }
    ::close(fd);
    return true;
}

std::string trimWhitespace(const std::string& s) {
    size_t a = 0;
    while (a < s.size() && std::isspace(static_cast<unsigned char>(s[a]))) ++a;
    size_t b = s.size();
    while (b > a && std::isspace(static_cast<unsigned char>(s[b - 1]))) --b;
    return s.substr(a, b - a);
}

} // namespace

std::string extractOpencoderSessionId(const std::string& stderrText) {
    const std::string needle = "[session ";
    size_t pos = stderrText.rfind(needle);
    if (pos == std::string::npos) return {};
    pos += needle.size();
    const size_t end = stderrText.find(']', pos);
    if (end == std::string::npos || end <= pos || end - pos > 128) return {};
    const std::string id = stderrText.substr(pos, end - pos);
    for (unsigned char c : id) {
        if (!std::isalnum(c) && c != '-' && c != '_') return {};
    }
    return id;
}

int cmdSee(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    bool drawGrid = true, drawSom = false, hasRegion = false, keepImage = false;
    RegionRect region;
    std::string imagePath, model, question;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (std::strcmp(argv[i], "--no-grid") == 0) {
            drawGrid = false;
        } else if (std::strcmp(argv[i], "--grid") == 0) {
            drawGrid = true;
        } else if (std::strcmp(argv[i], "--som") == 0) {
            drawSom = true;
        } else if (std::strcmp(argv[i], "--keep-image") == 0) {
            keepImage = true;
        } else if (std::strcmp(argv[i], "--region") == 0 && i + 1 < argc) {
            if (!parseRegionSpec(argv[++i], region)) {
                std::fprintf(stderr, "ior-desktop: invalid --region x,y,w,h\n");
                return 2;
            }
            hasRegion = true;
        } else if (std::strcmp(argv[i], "--image") == 0 && i + 1 < argc) {
            imagePath = argv[++i];
        } else if (std::strcmp(argv[i], "--model") == 0 && i + 1 < argc) {
            model = argv[++i];
        } else {
            if (!question.empty()) question.push_back(' ');
            question += argv[i];
        }
    }
    if (model.empty()) {
        if (const char* envModel = std::getenv("IOR_VISION_MODEL");
            envModel != nullptr && envModel[0] != '\0') {
            model = envModel;
        }
    }
    if (question.empty()) {
        question = "描述当前桌面和前台窗口的状态，并列出主要可交互控件及其精确逻辑像素中心坐标 (x, y)。";
    }

    const bool ownsImage = imagePath.empty();
    int ox = 0, oy = 0, w = 0, h = 0;
    size_t somCount = 0;
    std::string a11ySummary;
    if (ownsImage) {
        imagePath = makeTempDesktopPath("ior-see", ".png");
        if (!captureLogicalScreenshot(imagePath, drawGrid, hasRegion, region, ox, oy, w, h)) {
            return 1;
        }
        if (drawSom) {
            const auto boxes = queryA11ySomBoxes();
            somCount = boxes.size();
            drawSomBoxesOnPng(imagePath, boxes, ox, oy);
            a11ySummary = queryA11yCompactSummary(35);
        }
    } else {
        readPngDimensions(imagePath, w, h);
    }

    const std::string promptPath = makeTempDesktopPath("ior-see-pf", ".txt");
    const std::string sysPrompt =
        "你是 Linux 图形桌面视觉理解与 UI 定位助手（只分析附带截图，严禁调用任何工具）。\n"
        "截图像素与桌面逻辑坐标系 1:1 对应；若图上带有红/青网格与数字标尺，标尺即精确逻辑像素坐标；若图上带有洋红 SoM 标号框 e1..eN，请一并指出对应 ref。\n"
        "请用简洁中文回答：1) 概括当前前台界面状态；2) 凡涉及可点击/可输入/可滚动的目标控件，务必给出中心逻辑坐标 `(x=..., y=...)`（有 SoM 标号时附带 `ref=eN`），可直接用于 `ior-desktop click <x> <y>` 或 `ior-desktop act eN`。\n";
    if (!writePrivateFile(promptPath, sysPrompt)) {
        if (ownsImage && !keepImage) ::unlink(imagePath.c_str());
        std::fprintf(stderr, "ior-desktop: failed to stage vision prompt\n");
        return 1;
    }

    const std::string winText = captureWaylandWindowsText();
    std::string fullPrompt = "截图尺寸: " + std::to_string(w) + "x" + std::to_string(h) +
                             " (逻辑原点 origin=" + std::to_string(ox) + "," +
                             std::to_string(oy) + ")\n";
    if (!winText.empty()) fullPrompt += "当前窗口列表:\n" + winText + "\n";
    if (!a11ySummary.empty()) fullPrompt += "AT-SPI 交互元素摘要:\n" + a11ySummary + "\n";
    fullPrompt += "分析需求: " + question;

    std::vector<std::string> cmd = {
        "opencoder", "run", "--workdir", "/tmp", "--prompt-file", promptPath,
    };
    if (!model.empty()) {
        cmd.push_back("--model");
        cmd.push_back(model);
    }
    cmd.push_back("--image");
    cmd.push_back(imagePath);
    cmd.push_back("--");
    cmd.push_back(fullPrompt);

    std::string outStdout, outStderr;
    int rc = 1;
    const bool ok = runExecCapture(cmd, outStdout, outStderr, rc);
    ::unlink(promptPath.c_str());
    if (ownsImage && !keepImage) ::unlink(imagePath.c_str());
    const std::string sid = extractOpencoderSessionId(outStderr);
    if (!sid.empty()) {
        runSimpleQuiet({"opencoder", "session", "delete", sid});
    }
    if (!ok || rc != 0) {
        std::fprintf(stderr, "ior-desktop see failed (rc=%d): %s\n", rc,
                     trimWhitespace(outStderr).c_str());
        return 1;
    }
    const std::string answer = trimWhitespace(outStdout);
    if (jsonOut) {
        std::printf(
            "{\"ok\":true,\"width\":%d,\"height\":%d,\"origin_x\":%d,\"origin_y\":%d,"
            "\"grid\":%s,\"som\":%s,\"som_boxes\":%zu,\"image\":%s,\"analysis\":%s}\n",
            w, h, ox, oy, jsonBool(drawGrid), jsonBool(drawSom), somCount,
            (keepImage || !ownsImage) ? jsonQuote(imagePath).c_str() : "null",
            jsonQuote(answer).c_str());
        return 0;
    }
    if (keepImage || !ownsImage) {
        std::printf("screen\t%dx%d\torigin=%d,%d\timage=%s\n", w, h, ox, oy, imagePath.c_str());
    } else {
        std::printf("screen\t%dx%d\torigin=%d,%d\tgrid=%s\tsom=%zu\n", w, h, ox, oy,
                    drawGrid ? "on" : "off", somCount);
    }
    std::printf("%s\n", answer.c_str());
    return 0;
}

} // namespace ior
