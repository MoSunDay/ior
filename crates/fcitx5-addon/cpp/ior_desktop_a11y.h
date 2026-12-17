// Pure-functional C++ bridge to Linux AT-SPI2 helper (`ior_desktop_a11y.py`)
// for `a11y`, `act`, `click --ref`, `state --a11y`, and Set-of-Marks (`--som`).
#ifndef FCITX5_IOR_DESKTOP_A11Y_H_
#define FCITX5_IOR_DESKTOP_A11Y_H_

#include <cstdint>
#include <string>
#include <vector>

namespace ior {

struct SomBox {
    std::string ref;
    int x = 0;
    int y = 0;
    int w = 0;
    int h = 0;
    std::string role;
    std::string label;
};

struct CachedElementRef {
    std::string ref;
    std::string coordsSpace;
    int32_t centerX = 0;
    int32_t centerY = 0;
    bool hasAction = false;
};

std::string findA11yHelperScript();
int cmdA11y(int argc, char** argv);
int cmdAct(int argc, char** argv);
bool invokeA11yAct(const std::string& ref, const std::string& actionName,
                   bool quiet = false);
bool resolveCachedElementRef(const std::string& ref, CachedElementRef& out);
std::vector<SomBox> queryA11ySomBoxes();
std::string queryA11yCompactSummary(int maxNodes = 40);
std::string queryA11yElementsJson(int maxNodes = 40);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_A11Y_H_
