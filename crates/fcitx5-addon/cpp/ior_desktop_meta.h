// Pure-functional Cua-aligned diagnostics, tool introspection, and unified
// desktop state commands: `doctor`, `list-tools`, `describe`, and `state`.
#ifndef FCITX5_IOR_DESKTOP_META_H_
#define FCITX5_IOR_DESKTOP_META_H_

#include <string>

namespace ior {

bool findExecutableOnPath(const std::string& bin);
int cmdDoctor(int argc, char** argv);
int cmdListTools(int argc, char** argv);
int cmdDescribe(int argc, char** argv);
int cmdState(int argc, char** argv);

} // namespace ior

#endif // FCITX5_IOR_DESKTOP_META_H_
