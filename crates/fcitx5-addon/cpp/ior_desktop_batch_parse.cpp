// Pure-functional zero-dependency JSON parser for `ior-desktop batch` actions.
#include "ior_desktop_batch.h"
#include "ior_desktop_wl.h"

#include <cctype>
#include <cstdlib>

namespace ior {
namespace {

struct JsonCursor {
    const std::string* src = nullptr;
    size_t pos = 0;
};

void skipWs(JsonCursor& c) {
    while (c.pos < c.src->size() &&
           std::isspace(static_cast<unsigned char>((*c.src)[c.pos]))) {
        ++c.pos;
    }
}

bool consumeChar(JsonCursor& c, char ch) {
    skipWs(c);
    if (c.pos < c.src->size() && (*c.src)[c.pos] == ch) {
        ++c.pos;
        return true;
    }
    return false;
}

bool parseJsonString(JsonCursor& c, std::string& out) {
    skipWs(c);
    if (c.pos >= c.src->size() || (*c.src)[c.pos] != '"') return false;
    ++c.pos;
    out.clear();
    while (c.pos < c.src->size()) {
        const char ch = (*c.src)[c.pos++];
        if (ch == '"') return true;
        if (ch == '\\') {
            if (c.pos >= c.src->size()) return false;
            const char esc = (*c.src)[c.pos++];
            switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                default: out.push_back(esc); break;
            }
        } else {
            out.push_back(ch);
        }
    }
    return false;
}

bool parseJsonInt(JsonCursor& c, int32_t& out) {
    skipWs(c);
    const size_t start = c.pos;
    if (c.pos < c.src->size() && (*c.src)[c.pos] == '-') ++c.pos;
    if (c.pos >= c.src->size() || !std::isdigit(static_cast<unsigned char>((*c.src)[c.pos]))) {
        return false;
    }
    while (c.pos < c.src->size() && std::isdigit(static_cast<unsigned char>((*c.src)[c.pos]))) {
        ++c.pos;
    }
    const std::string intTok = c.src->substr(start, c.pos - start);
    if (c.pos < c.src->size() && (*c.src)[c.pos] == '.') {
        ++c.pos;
        while (c.pos < c.src->size() && std::isdigit(static_cast<unsigned char>((*c.src)[c.pos]))) {
            ++c.pos;
        }
    }
    out = static_cast<int32_t>(std::strtol(intTok.c_str(), nullptr, 10));
    return true;
}

bool parseJsonBool(JsonCursor& c, bool& out) {
    skipWs(c);
    if (c.src->compare(c.pos, 4, "true") == 0) { c.pos += 4; out = true; return true; }
    if (c.src->compare(c.pos, 5, "false") == 0) { c.pos += 5; out = false; return true; }
    return false;
}

bool skipJsonValue(JsonCursor& c);

bool skipJsonComposite(JsonCursor& c, char openCh, char closeCh) {
    if (!consumeChar(c, openCh)) return false;
    if (consumeChar(c, closeCh)) return true;
    while (true) {
        if (openCh == '{') {
            std::string k;
            if (!parseJsonString(c, k) || !consumeChar(c, ':')) return false;
        }
        if (!skipJsonValue(c)) return false;
        if (consumeChar(c, closeCh)) return true;
        if (!consumeChar(c, ',')) return false;
    }
}

bool skipJsonValue(JsonCursor& c) {
    skipWs(c);
    if (c.pos >= c.src->size()) return false;
    const char ch = (*c.src)[c.pos];
    if (ch == '"') { std::string tmp; return parseJsonString(c, tmp); }
    if (ch == '{') return skipJsonComposite(c, '{', '}');
    if (ch == '[') return skipJsonComposite(c, '[', ']');
    if (ch == 't' || ch == 'f') { bool b = false; return parseJsonBool(c, b); }
    if (c.src->compare(c.pos, 4, "null") == 0) { c.pos += 4; return true; }
    int32_t n = 0;
    return parseJsonInt(c, n);
}

bool parseStringArray(JsonCursor& c, std::vector<std::string>& out) {
    out.clear();
    if (!consumeChar(c, '[')) return false;
    if (consumeChar(c, ']')) return true;
    while (true) {
        std::string s;
        if (!parseJsonString(c, s)) return false;
        out.push_back(std::move(s));
        if (consumeChar(c, ']')) return true;
        if (!consumeChar(c, ',')) return false;
    }
}

bool parsePathArray(JsonCursor& c, std::vector<ScreenPoint>& out) {
    out.clear();
    if (!consumeChar(c, '[')) return false;
    if (consumeChar(c, ']')) return true;
    while (true) {
        ScreenPoint pt;
        if (!consumeChar(c, '[') || !parseJsonInt(c, pt.x) || !consumeChar(c, ',') ||
            !parseJsonInt(c, pt.y) || !consumeChar(c, ']')) {
            return false;
        }
        out.push_back(pt);
        if (consumeChar(c, ']')) return true;
        if (!consumeChar(c, ',')) return false;
    }
}

bool parseActionObject(JsonCursor& c, BatchAction& a, std::string& errOut) {
    if (!consumeChar(c, '{')) { errOut = "expected '{'"; return false; }
    if (consumeChar(c, '}')) { errOut = "empty action object"; return false; }
    while (true) {
        std::string key;
        if (!parseJsonString(c, key) || !consumeChar(c, ':')) {
            errOut = "invalid object field";
            return false;
        }
        bool ok = true;
        if (key == "action" || key == "type") ok = parseJsonString(c, a.action);
        else if (key == "x" || key == "x1") { ok = parseJsonInt(c, a.x); a.hasX = ok; }
        else if (key == "y" || key == "y1") { ok = parseJsonInt(c, a.y); a.hasY = ok; }
        else if (key == "x2") { ok = parseJsonInt(c, a.x2); a.hasX2 = ok; }
        else if (key == "y2") { ok = parseJsonInt(c, a.y2); a.hasY2 = ok; }
        else if (key == "button") ok = parseJsonString(c, a.button);
        else if (key == "count") ok = parseJsonInt(c, a.count);
        else if (key == "direction" || key == "dir") ok = parseJsonString(c, a.direction);
        else if (key == "steps") ok = parseJsonInt(c, a.steps);
        else if (key == "step_px") ok = parseJsonInt(c, a.stepPx);
        else if (key == "duration_ms") ok = parseJsonInt(c, a.durationMs);
        else if (key == "ms" || key == "delay_ms") ok = parseJsonInt(c, a.ms);
        else if (key == "key" || key == "combo") ok = parseJsonString(c, a.key);
        else if (key == "keys") ok = parseStringArray(c, a.keys);
        else if (key == "text") ok = parseJsonString(c, a.text);
        else if (key == "mode") ok = parseJsonString(c, a.mode);
        else if (key == "enter") ok = parseJsonBool(c, a.enter);
        else if (key == "query" || key == "window") ok = parseJsonString(c, a.query);
        else if (key == "ref") ok = parseJsonString(c, a.ref);
        else if (key == "path" || key == "points") ok = parsePathArray(c, a.path);
        else ok = skipJsonValue(c);

        if (!ok) {
            errOut = "invalid value for field '" + key + "'";
            return false;
        }
        if (consumeChar(c, '}')) break;
        if (!consumeChar(c, ',')) { errOut = "expected ',' or '}'"; return false; }
    }
    a.action = toLowerAscii(a.action);
    if (a.action.empty()) { errOut = "missing 'action' field"; return false; }
    return true;
}

} // namespace

bool parseBatchActionsJson(const std::string& json,
                           std::vector<BatchAction>& out,
                           std::string& errOut) {
    out.clear();
    JsonCursor c{&json, 0};
    if (!consumeChar(c, '[')) { errOut = "expected JSON array '['"; return false; }
    if (consumeChar(c, ']')) return true;
    while (true) {
        BatchAction a;
        if (!parseActionObject(c, a, errOut)) return false;
        out.push_back(std::move(a));
        if (consumeChar(c, ']')) break;
        if (!consumeChar(c, ',')) { errOut = "expected ',' or ']'"; return false; }
    }
    skipWs(c);
    if (c.pos != json.size()) { errOut = "trailing characters after JSON array"; return false; }
    return true;
}

} // namespace ior
