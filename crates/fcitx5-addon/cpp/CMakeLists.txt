# fcitx5 "ior" addon: thin C++ shell linked against the shared Rust ior-ffi crate.
# Written for fcitx5 5.1.x; see README.md in this directory.
cmake_minimum_required(VERSION 3.16)
project(fcitx5-ior C CXX)

set(IOR_WORKSPACE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../.." CACHE PATH
    "Cargo workspace root (contains target/)")
set(IOR_FFI_DIR "${IOR_WORKSPACE_DIR}/crates/ior-ffi" CACHE PATH
    "Directory of the shared ior-ffi cargo package")
set(IOR_RUST_STATICLIB "${IOR_WORKSPACE_DIR}/target/release/libior_engine.a")
set(IOR_RUST_CDYLIB "${IOR_WORKSPACE_DIR}/target/release/libior_engine.so")

find_package(Fcitx5Core REQUIRED)
find_package(Fcitx5Config REQUIRED)
find_package(Fcitx5Utils REQUIRED)
find_package(PkgConfig REQUIRED)
pkg_check_modules(WAYLAND_CLIENT REQUIRED IMPORTED_TARGET wayland-client)
pkg_check_modules(XKBCOMMON REQUIRED IMPORTED_TARGET xkbcommon)
pkg_check_modules(CAIRO REQUIRED IMPORTED_TARGET cairo)

# Build the shared Rust engine + host controller first (produces staticlib + cdylib).
add_custom_target(
  ior_rust ALL
  COMMAND cargo build --release -p ior-ffi
  WORKING_DIRECTORY "${IOR_WORKSPACE_DIR}"
  BYPRODUCTS "${IOR_RUST_STATICLIB}" "${IOR_RUST_CDYLIB}"
  COMMENT "Building shared ior Rust engine (libior_engine.a + libior_engine.so)"
  VERBATIM)

add_library(ior MODULE ioraddon.cpp config_ui.cpp voice_panel.cpp wayland_commit.cpp wayland_repeat.cpp)
add_dependencies(ior ior_rust)
target_include_directories(ior PRIVATE "${IOR_FFI_DIR}/include")
target_link_libraries(
  ior PRIVATE Fcitx5::Core Fcitx5::Config Fcitx5::Utils
  PkgConfig::WAYLAND_CLIENT
  ${IOR_RUST_STATICLIB} pthread dl m c)
set_target_properties(ior PROPERTIES CXX_STANDARD 17
                                      CXX_STANDARD_REQUIRED ON)

add_executable(ior-desktop
  ior_desktop.cpp
  ior_desktop_meta.cpp
  ior_desktop_a11y.cpp
  ior_desktop_wl.cpp
  ior_desktop_screen.cpp
  ior_desktop_pointer.cpp
  ior_desktop_xkb.cpp
  ior_desktop_keyboard.cpp
  ior_desktop_batch_parse.cpp
  ior_desktop_batch.cpp
  ior_desktop_grid.cpp
  ior_desktop_vision.cpp
  wlr_foreign_toplevel_v1.c
  wlr_virtual_input_v1.c)
target_link_libraries(ior-desktop PRIVATE
  PkgConfig::WAYLAND_CLIENT
  PkgConfig::XKBCOMMON
  PkgConfig::CAIRO)
set_target_properties(ior-desktop PROPERTIES CXX_STANDARD 17
                                              CXX_STANDARD_REQUIRED ON)

include(GNUInstallDirs)
if(NOT FCITX_INSTALL_ADDONDIR)
  set(FCITX_INSTALL_ADDONDIR "${CMAKE_INSTALL_LIBDIR}/fcitx5")
endif()
if(NOT FCITX_INSTALL_ADDONCFGDIR)
  set(FCITX_INSTALL_ADDONCFGDIR
      "${CMAKE_INSTALL_DATADIR}/fcitx5/addon")
endif()
if(NOT FCITX_INSTALL_INPUTMETHODDIR)
  set(FCITX_INSTALL_INPUTMETHODDIR
      "${CMAKE_INSTALL_DATADIR}/fcitx5/inputmethod")
endif()

install(TARGETS ior DESTINATION "${FCITX_INSTALL_ADDONDIR}")
install(FILES ior.conf DESTINATION "${FCITX_INSTALL_ADDONCFGDIR}")
install(FILES inputmethod/ior.conf DESTINATION "${FCITX_INSTALL_INPUTMETHODDIR}")

install(FILES "${IOR_WORKSPACE_DIR}/assets/ior.svg"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps"
        RENAME ior.svg)
install(FILES "${IOR_WORKSPACE_DIR}/assets/ior-48.png"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/48x48/apps"
        RENAME ior.png)

install(FILES "${IOR_RUST_CDYLIB}"
        DESTINATION "${CMAKE_INSTALL_LIBDIR}/ior")
install(FILES
        "${IOR_WORKSPACE_DIR}/scripts/ior_settings_backend.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_lexicon_backend.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_quick_add.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_lexicon_dialogs.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_lexicon_io_dialogs.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_lexicon_page.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_desktop_a11y_core.py"
        "${IOR_WORKSPACE_DIR}/scripts/ior_desktop_a11y.py"
        DESTINATION "${CMAKE_INSTALL_DATADIR}/ior")
install(TARGETS ior-desktop RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(PROGRAMS
        "${IOR_WORKSPACE_DIR}/scripts/ior-settings"
        "${IOR_WORKSPACE_DIR}/scripts/ior-lex"
        DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(FILES ior-settings.desktop
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
