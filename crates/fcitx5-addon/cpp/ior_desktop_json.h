// Pure-functional zero-dependency JSON encoding helpers for `ior-desktop`.
#ifndef FCITX5_IOR_DESKTOP_JSON_H_
#define FCITX5_IOR_DESKTOP_JSON_H_

#include <cstdio>
#include <cstring>
#include <string>

namespace ior {

inline bool hasFlag(int argc, char** argv, const char* flag) {
    for (int i = 2; i < argc; ++i) {
        if (std::strcmp(argv[i], flag) == 0) {
            return true;
        }
    }
    return false;
}

inline std::string jsonEscape(const std::string& input) {
    std::string out;
    out.reserve(input.size() + 16);
    for (unsigned char c : input) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    return out;
}

inline std::string jsonQuote(const std::string& input) {
    return "\"" + jsonEscape(input) + "\"";
}

inline const char* jsonBool(bool v) {
    return v ? "true" : "false";
}

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_JSON_H_
