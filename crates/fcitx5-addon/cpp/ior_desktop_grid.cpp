// Pure-functional Wayland screenshot capture (`grim -s 1`) and Cairo logical
// coordinate grid overlay (`screenshot` subcommand).
#include "ior_desktop_vision.h"
#include "ior_desktop_input.h"
#include "ior_desktop_json.h"

#include <cairo.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <vector>

namespace ior {
namespace {

unsigned long long monotonicMs() {
    struct timespec ts {};
    ::clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<unsigned long long>(ts.tv_sec) * 1000ULL +
           static_cast<unsigned long long>(ts.tv_nsec) / 1000000ULL;
}

void drawPillLabel(cairo_t* cr, double x, double y, const char* text) {
    cairo_text_extents_t ext {};
    cairo_text_extents(cr, text, &ext);
    const double padX = 4.0, padY = 2.0;
    cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.72);
    cairo_rectangle(cr, x, y, ext.width + padX * 2.0, ext.height + padY * 2.0);
    cairo_fill(cr);
    cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.96);
    cairo_move_to(cr, x + padX - ext.x_bearing, y + padY - ext.y_bearing);
    cairo_show_text(cr, text);
}

bool execSimple(const std::vector<std::string>& argv) {
    const pid_t pid = ::fork();
    if (pid == 0) {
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

} // namespace

std::string makeTempDesktopPath(const char* prefix, const char* ext) {
    return std::string("/tmp/") + prefix + "-" + std::to_string(::getpid()) + "-" +
           std::to_string(monotonicMs()) + ext;
}

bool readPngDimensions(const std::string& path, int& outW, int& outH) {
    cairo_surface_t* surf = cairo_image_surface_create_from_png(path.c_str());
    if (cairo_surface_status(surf) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surf);
        return false;
    }
    outW = cairo_image_surface_get_width(surf);
    outH = cairo_image_surface_get_height(surf);
    cairo_surface_destroy(surf);
    return outW > 0 && outH > 0;
}

bool parseRegionSpec(const std::string& spec, RegionRect& out) {
    int vals[4] = {0, 0, 0, 0};
    size_t start = 0;
    for (int i = 0; i < 4; ++i) {
        const size_t pos = spec.find(',', start);
        const std::string tok =
            (i < 3) ? (pos == std::string::npos ? "" : spec.substr(start, pos - start))
                    : spec.substr(start);
        if (tok.empty() || (i == 3 && tok.find(',') != std::string::npos)) return false;
        char* end = nullptr;
        const long v = std::strtol(tok.c_str(), &end, 10);
        if (end == tok.c_str() || *end != '\0') return false;
        vals[i] = static_cast<int>(v);
        start = pos + 1;
    }
    if (vals[2] <= 0 || vals[3] <= 0) return false;
    out = {vals[0], vals[1], vals[2], vals[3]};
    return true;
}

bool drawCoordinateGridOnPng(const std::string& pngPath, int originX, int originY,
                             int* outWidth, int* outHeight) {
    cairo_surface_t* surf = cairo_image_surface_create_from_png(pngPath.c_str());
    if (cairo_surface_status(surf) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surf);
        return false;
    }
    const int w = cairo_image_surface_get_width(surf);
    const int h = cairo_image_surface_get_height(surf);
    if (outWidth != nullptr) *outWidth = w;
    if (outHeight != nullptr) *outHeight = h;

    cairo_t* cr = cairo_create(surf);
    cairo_select_font_face(cr, "Sans", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_BOLD);
    cairo_set_font_size(cr, 12.0);

    // Minor grid every 100 logical px.
    cairo_set_line_width(cr, 1.0);
    cairo_set_source_rgba(cr, 0.0, 0.85, 1.0, 0.22);
    for (int x = 100; x < w; x += 100) {
        if (x % 200 == 0) continue;
        cairo_move_to(cr, x + 0.5, 0.0);
        cairo_line_to(cr, x + 0.5, h);
    }
    for (int y = 100; y < h; y += 100) {
        if (y % 200 == 0) continue;
        cairo_move_to(cr, 0.0, y + 0.5);
        cairo_line_to(cr, w, y + 0.5);
    }
    cairo_stroke(cr);

    // Major grid every 200 logical px.
    cairo_set_line_width(cr, 1.2);
    cairo_set_source_rgba(cr, 1.0, 0.30, 0.15, 0.48);
    for (int x = 200; x < w; x += 200) {
        cairo_move_to(cr, x + 0.5, 0.0);
        cairo_line_to(cr, x + 0.5, h);
    }
    for (int y = 200; y < h; y += 200) {
        cairo_move_to(cr, 0.0, y + 0.5);
        cairo_line_to(cr, w, y + 0.5);
    }
    cairo_stroke(cr);

    char label[64];
    for (int x = 200; x < w - 30; x += 200) {
        std::snprintf(label, sizeof(label), "%d", originX + x);
        drawPillLabel(cr, x + 3.0, 4.0, label);
    }
    for (int y = 200; y < h - 20; y += 200) {
        std::snprintf(label, sizeof(label), "%d", originY + y);
        drawPillLabel(cr, 4.0, y + 3.0, label);
    }
    for (int y = 400; y < h - 40; y += 400) {
        for (int x = 400; x < w - 80; x += 400) {
            std::snprintf(label, sizeof(label), "%d,%d", originX + x, originY + y);
            drawPillLabel(cr, x + 3.0, y + 3.0, label);
        }
    }
    std::snprintf(label, sizeof(label), "%dx%d @(%d,%d)", w, h, originX, originY);
    drawPillLabel(cr, 4.0, 4.0, label);

    cairo_destroy(cr);
    const cairo_status_t st = cairo_surface_write_to_png(surf, pngPath.c_str());
    cairo_surface_destroy(surf);
    return st == CAIRO_STATUS_SUCCESS;
}

bool drawSomBoxesOnPng(const std::string& pngPath,
                       const std::vector<SomBox>& boxes, int originX,
                       int originY) {
    if (boxes.empty()) return true;
    cairo_surface_t* surf = cairo_image_surface_create_from_png(pngPath.c_str());
    if (cairo_surface_status(surf) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surf);
        return false;
    }
    const int w = cairo_image_surface_get_width(surf);
    const int h = cairo_image_surface_get_height(surf);
    cairo_t* cr = cairo_create(surf);
    cairo_select_font_face(cr, "Sans", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_BOLD);
    cairo_set_font_size(cr, 11.0);
    for (const auto& b : boxes) {
        const double rx = static_cast<double>(b.x - originX);
        const double ry = static_cast<double>(b.y - originY);
        if (rx + b.w <= 0 || ry + b.h <= 0 || rx >= w || ry >= h) continue;
        cairo_set_line_width(cr, 2.0);
        cairo_set_source_rgba(cr, 0.92, 0.16, 0.72, 0.85);
        cairo_rectangle(cr, rx + 1.0, ry + 1.0, std::max(2, b.w - 2), std::max(2, b.h - 2));
        cairo_stroke(cr);
        const double lx = rx < 0.0 ? 2.0 : rx;
        const double ly = (ry - 16.0 >= 0.0) ? (ry - 16.0) : (ry + 2.0);
        drawPillLabel(cr, lx, ly, b.ref.c_str());
    }
    cairo_destroy(cr);
    const cairo_status_t st = cairo_surface_write_to_png(surf, pngPath.c_str());
    cairo_surface_destroy(surf);
    return st == CAIRO_STATUS_SUCCESS;
}

bool captureLogicalScreenshot(const std::string& path, bool drawGrid,
                              bool hasRegion, const RegionRect& region,
                              int& outOriginX, int& outOriginY, int& outW,
                              int& outH) {
    DesktopScreen scr;
    const bool hasScr = queryDesktopScreen(scr);
    outOriginX = hasRegion ? region.x : (hasScr ? scr.minX : 0);
    outOriginY = hasRegion ? region.y : (hasScr ? scr.minY : 0);

    std::vector<std::string> cmd = {"grim", "-s", "1"};
    if (hasRegion) {
        cmd.push_back("-g");
        cmd.push_back(std::to_string(region.x) + "," + std::to_string(region.y) +
                      " " + std::to_string(region.w) + "x" +
                      std::to_string(region.h));
    }
    cmd.push_back(path);
    if (!execSimple(cmd)) {
        std::fprintf(stderr, "ior-desktop: grim screenshot failed\n");
        return false;
    }
    ::chmod(path.c_str(), 0600);
    if (drawGrid) {
        return drawCoordinateGridOnPng(path, outOriginX, outOriginY, &outW, &outH);
    }
    if (!readPngDimensions(path, outW, outH)) {
        outW = hasRegion ? region.w : scr.width;
        outH = hasRegion ? region.h : scr.height;
    }
    return true;
}

int cmdScreenshot(int argc, char** argv) {
    const bool jsonOut = hasFlag(argc, argv, "--json");
    bool drawGrid = false;
    bool drawSom = false;
    bool hasRegion = false;
    RegionRect region;
    std::string outPath;
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], "--json") == 0) continue;
        if (std::strcmp(argv[i], "--grid") == 0) {
            drawGrid = true;
        } else if (std::strcmp(argv[i], "--som") == 0) {
            drawSom = true;
        } else if (std::strcmp(argv[i], "--region") == 0 && i + 1 < argc) {
            if (!parseRegionSpec(argv[++i], region)) {
                std::fprintf(stderr, "ior-desktop: invalid --region x,y,w,h\n");
                return 2;
            }
            hasRegion = true;
        } else if (std::strcmp(argv[i], "--out") == 0 && i + 1 < argc) {
            outPath = argv[++i];
        } else if (outPath.empty()) {
            outPath = argv[i];
        } else {
            std::fprintf(stderr, "usage: ior-desktop screenshot [--grid] [--som] [--region x,y,w,h] [--out path] [--json]\n");
            return 2;
        }
    }
    if (outPath.empty()) outPath = makeTempDesktopPath("ior-screen", ".png");
    int ox = 0, oy = 0, w = 0, h = 0;
    if (!captureLogicalScreenshot(outPath, drawGrid, hasRegion, region, ox, oy, w, h)) {
        return 1;
    }
    size_t somCount = 0;
    if (drawSom) {
        const auto boxes = queryA11ySomBoxes();
        somCount = boxes.size();
        drawSomBoxesOnPng(outPath, boxes, ox, oy);
    }
    if (jsonOut) {
        std::printf(
            "{\"ok\":true,\"path\":%s,\"width\":%d,\"height\":%d,\"origin_x\":%d,"
            "\"origin_y\":%d,\"grid\":%s,\"som\":%s,\"som_boxes\":%zu}\n",
            jsonQuote(outPath).c_str(), w, h, ox, oy, jsonBool(drawGrid),
            jsonBool(drawSom), somCount);
    } else {
        std::printf("screenshot\t%s\t%dx%d\torigin=%d,%d\tgrid=%s\tsom=%zu\n",
                    outPath.c_str(), w, h, ox, oy, drawGrid ? "on" : "off", somCount);
    }
    return 0;
}

} // namespace ior
