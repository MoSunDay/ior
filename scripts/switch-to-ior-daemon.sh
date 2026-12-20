#!/usr/bin/env bash
# Build, install, and cut over systemd --user from fcitx5.service to standalone ior-daemon.service
# (with one-command --rollback back to fcitx5.service).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN_DIR="${IOR_BIN_DIR:-$HOME/.local/bin}"
UNIT_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AUTOSTART_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/org.fcitx.Fcitx5.desktop"
RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
SOCK_PATH="$RUNTIME_DIR/ior-daemon.sock"

MODE="switch"
SKIP_BUILD=0

usage() {
    cat <<'EOF'
Usage: scripts/switch-to-ior-daemon.sh [OPTIONS]

Options:
  --no-build      Skip `cargo build --release -p ior-linux-daemon --bin ior-daemon`
  --install-only  Install binary, launcher, and systemd unit without touching fcitx5.service
  --rollback      Stop/disable ior-daemon.service and restore fcitx5.service
  -h, --help      Show this help message
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --no-build) SKIP_BUILD=1 ;;
        --install-only) MODE="install-only" ;;
        --rollback) MODE="rollback" ;;
        -h|--help) usage; exit 0 ;;
        *) echo "switch-to-ior-daemon: unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

atomic_install() {
    local src="$1"
    local dst="$2"
    local mode="$3"
    local tmp="${dst}.tmp.$$"
    mkdir -p "$(dirname "$dst")"
    cp -f "$src" "$tmp"
    chmod "$mode" "$tmp"
    mv -f "$tmp" "$dst"
}

install_files() {
    local bin_src="$REPO_ROOT/target/release/ior-daemon"
    if [ "$SKIP_BUILD" -eq 0 ]; then
        echo "[ior] Building release ior-daemon..."
        (cd "$REPO_ROOT" && cargo build --release -p ior-linux-daemon --bin ior-daemon)
    fi
    if [ ! -x "$bin_src" ]; then
        echo "switch-to-ior-daemon: release binary not found at $bin_src" >&2
        exit 1
    fi
    atomic_install "$bin_src" "$BIN_DIR/ior-daemon" 0755
    atomic_install "$REPO_ROOT/scripts/ior-daemon-launch" "$BIN_DIR/ior-daemon-launch" 0755
    atomic_install "$REPO_ROOT/scripts/ior-daemon.service" "$UNIT_DIR/ior-daemon.service" 0644
    systemctl --user daemon-reload
    echo "[ior] Installed:"
    echo "  binary:   $BIN_DIR/ior-daemon"
    echo "  launcher: $BIN_DIR/ior-daemon-launch"
    echo "  unit:     $UNIT_DIR/ior-daemon.service"
}

wait_for_socket() {
    local i=0
    while [ "$i" -lt 100 ]; do
        if [ -S "$SOCK_PATH" ] && "$BIN_DIR/ior-daemon" --status >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.1
        i=$((i + 1))
    done
    return 1
}

set_fcitx5_autostart_hidden() {
    local hidden="$1"
    [ -f "$AUTOSTART_FILE" ] || return 0
    if [ "$hidden" = "true" ]; then
        if grep -q '^Hidden=' "$AUTOSTART_FILE"; then
            sed -i 's/^Hidden=.*/Hidden=true/' "$AUTOSTART_FILE"
        else
            printf '\nHidden=true\n' >> "$AUTOSTART_FILE"
        fi
    else
        sed -i '/^Hidden=true$/d' "$AUTOSTART_FILE"
    fi
}

do_switch() {
    install_files
    echo "[ior] Stopping and disabling legacy fcitx5.service..."
    set_fcitx5_autostart_hidden true
    systemctl --user stop fcitx5.service 2>/dev/null || true
    systemctl --user disable fcitx5.service 2>/dev/null || true
    pkill -x fcitx5 2>/dev/null || true
    # Brief wait so Wayland IM v1/v2 & D-Bus portal names release cleanly.
    local w=0
    while pgrep -x fcitx5 >/dev/null 2>&1 && [ "$w" -lt 30 ]; do
        sleep 0.1
        w=$((w + 1))
    done

    echo "[ior] Enabling and starting standalone ior-daemon.service..."
    systemctl --user enable ior-daemon.service
    systemctl --user restart ior-daemon.service

    if ! wait_for_socket; then
        echo "switch-to-ior-daemon: ior-daemon did not become ready within 10s" >&2
        systemctl --user status ior-daemon.service --no-pager >&2 || true
        exit 1
    fi

    echo "[ior] Cutover complete! Live diagnostics:"
    "$BIN_DIR/ior-daemon" --doctor
    echo "[ior] Live status:"
    "$BIN_DIR/ior-daemon" --status
}

do_rollback() {
    echo "[ior] Rolling back: stopping and disabling ior-daemon.service..."
    systemctl --user stop ior-daemon.service 2>/dev/null || true
    systemctl --user disable ior-daemon.service 2>/dev/null || true
    pkill -x ior-daemon 2>/dev/null || true
    local w=0
    while pgrep -x ior-daemon >/dev/null 2>&1 && [ "$w" -lt 30 ]; do
        sleep 0.1
        w=$((w + 1))
    done

    echo "[ior] Restoring fcitx5.service..."
    set_fcitx5_autostart_hidden false
    systemctl --user enable fcitx5.service
    systemctl --user start fcitx5.service
    systemctl --user status fcitx5.service --no-pager || true
    echo "[ior] Rollback complete."
}

case "$MODE" in
    install-only) install_files ;;
    switch) do_switch ;;
    rollback) do_rollback ;;
esac
