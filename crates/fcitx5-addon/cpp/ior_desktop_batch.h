// Pure-functional single-session Wayland batch action runner (`ior-desktop batch`).
// Executes a JSON array of Cua-aligned actions over one shared virtual pointer
// and virtual keyboard session so `mouse_down`/`mouse_up` and `key_down`/`key_up`
// persist across steps with zero background daemon.
#ifndef FCITX5_IOR_DESKTOP_BATCH_H_
#define FCITX5_IOR_DESKTOP_BATCH_H_

#include "ior_desktop_input.h"

#include <cstdint>
#include <string>
#include <vector>

namespace ior {

struct BatchAction {
    std::string action;
    int32_t x = 0;
    int32_t y = 0;
    int32_t x2 = 0;
    int32_t y2 = 0;
    bool hasX = false;
    bool hasY = false;
    bool hasX2 = false;
    bool hasY2 = false;
    std::string button = "left";
    int32_t count = 1;
    std::string direction;
    int32_t steps = 0;
    int32_t stepPx = 15;
    int32_t durationMs = 300;
    int32_t ms = 0;
    std::string key;
    std::vector<std::string> keys;
    std::string text;
    std::string mode;
    bool enter = false;
    std::string query;
    std::string ref;
    std::vector<ScreenPoint> path;
};

// Pure JSON array parser (unit-tested without Wayland).
bool parseBatchActionsJson(const std::string& json,
                           std::vector<BatchAction>& out,
                           std::string& errOut);

int cmdBatch(int argc, char** argv);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_BATCH_H_
