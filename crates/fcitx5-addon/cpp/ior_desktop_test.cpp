// Hermetic pure-functional unit tests for `ior-desktop` Cua-aligned Computer Use
// parsing, batch JSON decoding, coordinate clamping, key combos, JSON escaping,
// and Cairo coordinate grid + Set-of-Marks (SoM) rendering.
#include "ior_desktop_a11y.h"
#include "ior_desktop_batch.h"
#include "ior_desktop_input.h"
#include "ior_desktop_json.h"
#include "ior_desktop_vision.h"
#include "ior_desktop_wl.h"

#include <cairo.h>
#include <cassert>
#include <cstdio>
#include <linux/input-event-codes.h>
#include <unistd.h>

namespace {

void testMouseButtonsPointsAndClamp() {
    uint32_t code = 0;
    assert(ior::parseMouseButton("left", code) && code == BTN_LEFT);
    assert(ior::parseMouseButton("RIGHT", code) && code == BTN_RIGHT);
    assert(ior::parseMouseButton("middle", code) && code == BTN_MIDDLE);
    assert(!ior::parseMouseButton("bogus", code));

    ior::ScreenPoint pt;
    assert(ior::parsePointSpec("960,640", pt) && pt.x == 960 && pt.y == 640);
    assert(ior::parsePointSpec("-10,0", pt) && pt.x == -10 && pt.y == 0);
    assert(!ior::parsePointSpec("10,20,30", pt));
    assert(!ior::parsePointSpec("10", pt));

    assert(ior::clampToExtent(-50, 0, 1920) == 0);
    assert(ior::clampToExtent(960, 0, 1920) == 960);
    assert(ior::clampToExtent(5000, 0, 1920) == 1919);
    assert(ior::clampToExtent(200, 100, 500) == 100);
}

void testKeyCombosJsonAndAscii() {
    ior::KeyCombo c;
    assert(ior::parseKeyCombo("ctrl+shift+t", c));
    assert(c.ctrl && c.shift && !c.alt && !c.superMod && c.keyName == "t");

    assert(ior::parseKeyCombo("Alt+Left", c));
    assert(!c.ctrl && !c.shift && c.alt && !c.superMod && c.keyName == "Left");

    assert(ior::parseKeyCombo("command+Return", c));
    assert(c.superMod && c.keyName == "Return");

    assert(ior::parseKeyCombo("+", c));
    assert(c.keyName == "plus");

    assert(!ior::parseKeyCombo("", c));
    assert(!ior::parseKeyCombo("ctrl+", c));
    assert(!ior::parseKeyCombo("badmod+a", c));

    assert(ior::isPurePrintableAscii("https://github.com/MoSunDay/ior?q=1"));
    assert(!ior::isPurePrintableAscii("打开火狐浏览器"));
    assert(!ior::isPurePrintableAscii("line1\nline2"));

    assert(ior::isTerminalAppId("terminator-rust"));
    assert(ior::isTerminalAppId("Alacritty"));
    assert(!ior::isTerminalAppId("firefox_firefox"));

    assert(ior::jsonEscape("a\"b\\c\nd\te") == "a\\\"b\\\\c\\nd\\te");
}

void testBatchJsonParser() {
    std::vector<ior::BatchAction> actions;
    std::string err;
    const std::string payload = R"([
        {"action": "key_down", "key": "ctrl"},
        {"action": "key", "combo": "a"},
        {"action": "hotkey", "keys": ["ctrl", "shift", "t"]},
        {"action": "type", "text": "hello \"world\"\n", "enter": true},
        {"action": "drag_path", "points": [[100, 200], [300, 200], [300, 400]], "steps": 8, "extra": {"ignored": [1, true, null]}},
        {"action": "act", "ref": "e3"},
        {"action": "scroll", "direction": "down", "steps": 6, "x": 500, "y": 500}
    ])";
    assert(ior::parseBatchActionsJson(payload, actions, err));
    assert(actions.size() == 7);
    assert(actions[0].action == "key_down" && actions[0].key == "ctrl");
    assert(actions[1].action == "key" && actions[1].key == "a");
    assert(actions[2].action == "hotkey" && actions[2].keys.size() == 3);
    assert(actions[3].text == "hello \"world\"\n" && actions[3].enter);
    assert(actions[4].path.size() == 3 && actions[4].path[2].x == 300 && actions[4].path[2].y == 400);
    assert(actions[5].action == "act" && actions[5].ref == "e3");
    assert(actions[6].direction == "down" && actions[6].steps == 6);

    assert(!ior::parseBatchActionsJson("{}", actions, err));
    assert(!ior::parseBatchActionsJson("[{}]", actions, err));
    assert(!ior::parseBatchActionsJson("[{\"action\":\"move\",\"x\":10}] trailing", actions, err));
}

void testRegionSessionGridAndSomOverlay() {
    ior::RegionRect r;
    assert(ior::parseRegionSpec("100,200,800,600", r));
    assert(r.x == 100 && r.y == 200 && r.w == 800 && r.h == 600);
    assert(!ior::parseRegionSpec("0,0,0,600", r));
    assert(!ior::parseRegionSpec("1,2,3", r));

    assert(ior::extractOpencoderSessionId(
               "▸ bash ...\n[session 01M9ZG0RMDXDMAG174JETDQTQ4]\n") ==
           "01M9ZG0RMDXDMAG174JETDQTQ4");
    assert(ior::extractOpencoderSessionId("no session here").empty());

    const std::string pngPath = ior::makeTempDesktopPath("ior-grid-test", ".png");
    cairo_surface_t* surf = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 640, 480);
    cairo_t* cr = cairo_create(surf);
    cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
    cairo_paint(cr);
    cairo_destroy(cr);
    assert(cairo_surface_write_to_png(surf, pngPath.c_str()) == CAIRO_STATUS_SUCCESS);
    cairo_surface_destroy(surf);

    int outW = 0, outH = 0;
    assert(ior::drawCoordinateGridOnPng(pngPath, 100, 200, &outW, &outH));
    assert(outW == 640 && outH == 480);

    std::vector<ior::SomBox> boxes = {
        {"e1", 150, 250, 120, 40, "push button", "Submit"},
    };
    assert(ior::drawSomBoxesOnPng(pngPath, boxes, 100, 200));

    cairo_surface_t* check = cairo_image_surface_create_from_png(pngPath.c_str());
    assert(cairo_surface_status(check) == CAIRO_STATUS_SUCCESS);
    const unsigned char* data = cairo_image_surface_get_data(check);
    const int stride = cairo_image_surface_get_stride(check);
    const uint32_t gridPx = *reinterpret_cast<const uint32_t*>(data + 250 * stride + 200 * 4);
    assert((gridPx & 0x00FFFFFFU) != 0x00FFFFFFU);
    // SoM box for (150-100, 250-200) = (50, 50) draws border at x=51, y=51.
    const uint32_t somPx = *reinterpret_cast<const uint32_t*>(data + 51 * stride + 51 * 4);
    assert((somPx & 0x00FFFFFFU) != 0x00FFFFFFU);
    cairo_surface_destroy(check);
    ::unlink(pngPath.c_str());
}

} // namespace

int main() {
    testMouseButtonsPointsAndClamp();
    testKeyCombosJsonAndAscii();
    testBatchJsonParser();
    testRegionSessionGridAndSomOverlay();
    std::printf("ior_desktop_test: all checks passed\n");
    return 0;
}
