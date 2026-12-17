// Pure-functional Wayland screenshot (`grim -s 1`), Cairo logical coordinate
// grid overlay, and multimodal vision analysis (`ior-desktop see`).
#ifndef FCITX5_IOR_DESKTOP_VISION_H_
#define FCITX5_IOR_DESKTOP_VISION_H_

#include "ior_desktop_a11y.h"

#include <string>
#include <vector>

namespace ior {

struct RegionRect {
    int x = 0;
    int y = 0;
    int w = 0;
    int h = 0;
};

// Pure helpers (unit-tested without Wayland or external binaries).
std::string makeTempDesktopPath(const char* prefix, const char* ext);
bool readPngDimensions(const std::string& path, int& outW, int& outH);
bool parseRegionSpec(const std::string& spec, RegionRect& out);
bool drawCoordinateGridOnPng(const std::string& pngPath, int originX, int originY,
                             int* outWidth = nullptr, int* outHeight = nullptr);
bool drawSomBoxesOnPng(const std::string& pngPath,
                       const std::vector<SomBox>& boxes, int originX,
                       int originY);
bool captureLogicalScreenshot(const std::string& path, bool drawGrid,
                              bool hasRegion, const RegionRect& region,
                              int& outOriginX, int& outOriginY, int& outW,
                              int& outH);
std::string extractOpencoderSessionId(const std::string& stderrText);

// CLI subcommands: `screenshot` and `see`.
int cmdScreenshot(int argc, char** argv);
int cmdSee(int argc, char** argv);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_VISION_H_
