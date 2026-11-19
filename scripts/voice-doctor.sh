#!/usr/bin/env bash
# ior voice doctor: layered diagnosis of the voice-input pipeline.
#
# Layers (each check prints [ ok ] / [WARN] / [FAIL] plus a hint):
#   1 config   - user config exists and carries the keys the engine needs
#   2 capture  - a recorder binary is resolvable (or a custom command set)
#   3 asr-net  - /v1/models answers and serves an audio-looking model
#   4 install  - installed libior.so matches the build, 12 voice symbols
#   5 runtime  - fcitx5 runs the addon, startup journal anchors present
#   6 cabi     - (--full) host-direct C ABI driver incl. a real
#                transcription roundtrip and the error channel
#
# Read-only by design: nothing here edits the config, restarts fcitx5,
# or talks to the ASR endpoint in a mutating way. Exit code = number of
# FAIL checks (0 = healthy; WARNs never fail the run).
#
# Usage: scripts/voice-doctor.sh [--full]
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/fcitx5/ior/config.toml"
INSTALLED=/usr/lib/x86_64-linux-gnu/fcitx5/libior.so
# README builds at the workspace root; keep the in-tree path as a fallback
# for older runbooks (docs/M1-VERIFY.md).
if [ -f "$ROOT/build/libior.so" ]; then
    BUILT="$ROOT/build/libior.so"
else
    BUILT="$ROOT/crates/fcitx5-addon/cpp/build/libior.so"
fi
CDYLIB="$ROOT/target/release/libior_engine.so"
FAILS=0

say()  { printf '%s\n' "$*"; }
ok()   { say "[ ok ] $*"; }
warn() { say "[WARN] $*"; }
fail() { say "[FAIL] $*"; FAILS=$((FAILS + 1)); }

section() { say; say "== $1 =="; }

# --- layer 1: config ------------------------------------------------------
section "1 config ($CONFIG)"
if [ ! -f "$CONFIG" ]; then
    fail "config missing - engine falls back to defaults (hotkey ctrl+grave)"
    warn "template: copy from README or docs/VOICE-VERIFY.md, then restart fcitx5"
else
    ok "config present"
    grep -q '^hotkey' "$CONFIG" 2>/dev/null \
        || grep -q 'hotkey *= *"' "$CONFIG" \
        && ok "hotkey configured" \
        || warn "no hotkey line - default ctrl+grave applies"
    if grep -q 'endpoint *= *"https://' "$CONFIG"; then
        fail "https endpoint: the builtin client speaks http:// only"
    else
        grep -q 'endpoint *= *"http://' "$CONFIG" \
            && ok "endpoint is http://" \
            || warn "no [llm.asr] endpoint line - default node02 applies"
    fi
    grep -Eq 'model *= *"auto"' "$CONFIG" \
        && ok "model = auto (probes /v1/models at startup)" \
        || warn "model not auto - a renamed server model needs a manual edit"
    mode="$(sed -n 's/.*hotkey_mode *= *"\([^"]*\)".*/\1/p' "$CONFIG" | head -1)"
    case "$mode" in
        hold)   ok "hotkey_mode = hold (release applies release_action)" ;;
        toggle) ok "hotkey_mode = toggle (second press stops + transcribes)" ;;
        "")     warn "no hotkey_mode line - default toggle applies" ;;
        *)      fail "unknown hotkey_mode '$mode' - expected hold or toggle" ;;
    esac
    action="$(sed -n 's/.*release_action *= *"\([^"]*\)".*/\1/p' "$CONFIG" | head -1)"
    case "$action" in
        transcribe|cancel) ok "release_action = $action" ;;
        "") warn "no release_action line - default transcribe applies" ;;
        *)  fail "unknown release_action '$action' - expected transcribe or cancel" ;;
    esac
    CONTEXT_CHARS="$(sed -n 's/.*context_chars *= *\([0-9][0-9]*\).*/\1/p' "$CONFIG" | head -1)"
    CONTEXT_CHARS="${CONTEXT_CHARS:-0}"
    if [ "$CONTEXT_CHARS" -gt 0 ]; then
        ok "context_chars = $CONTEXT_CHARS (remote ASR prompt tail)"
    else
        ok "context_chars = 0 (ASR prompt context off)"
    fi
fi

# --- layer 2: capture -----------------------------------------------------
section "2 capture"
if grep -Eq 'capture_command *= *"(auto|[a-z])' "$CONFIG" 2>/dev/null \
   && ! grep -q 'capture_command *= *"auto"' "$CONFIG"; then
    cmd="$(sed -n 's/.*capture_command *= *"\([^"]*\)".*/\1/p' "$CONFIG" | head -1)"
    bin="${cmd%% *}"
    if command -v "$bin" >/dev/null 2>&1; then
        ok "custom capture command resolves: $bin"
    else
        fail "custom capture command not found: $bin"
    fi
else
    for rec in pw-record parecord arecord; do
        if command -v "$rec" >/dev/null 2>&1; then
            ok "recorder available: $rec (capture_command auto)"
            rec=found
            break
        fi
    done
    [ "${rec:-}" = found ] || fail "no pw-record/parecord/arecord - set voice.capture_command"
fi

# --- layer 3: asr endpoint ------------------------------------------------
section "3 asr-net"
ASR_ENDPOINT="$(sed -n 's/.*endpoint *= *"\(http:\/\/[^"]*\)".*/\1/p' "$CONFIG" 2>/dev/null | head -1)"
ASR_ENDPOINT="${ASR_ENDPOINT:-http://node02:8000/v1/audio/transcriptions}"
endpoint="$(printf '%s\n' "$ASR_ENDPOINT" | sed -n 's#\(http://[^/]*\).*#\1#p')"
endpoint="${endpoint:-http://node02:8000}"
if body="$(curl -sf -m 4 "$endpoint/v1/models" 2>/dev/null)"; then
    ok "$endpoint/v1/models answers"
    if printf '%s' "$body" | grep -Eqi '"id"[^,]*(whisper|asr|sensevoice|paraformer)'; then
        model="$(printf '%s' "$body" | grep -Eoi '"id"[^,]*(whisper|asr|sensevoice|paraformer)[^,"]*' | head -1)"
        ok "audio model served: $model"
    else
        fail "no audio-looking model id in /v1/models - asr model auto cannot resolve"
    fi
    if [ "${CONTEXT_CHARS:-0}" -gt 0 ]; then
        v="$(curl -sf -m 4 "$endpoint/version" 2>/dev/null | tr -d '\r\n"' | head -c 40)"
        if [ -z "$v" ]; then
            warn "context_chars > 0 but /version unavailable - cannot verify vLLM >= 0.24"
        elif printf '0.24.0\n%s\n' "$v" | sort -V -C; then
            ok "vLLM $v consumes the ASR prompt field (>= 0.24)"
        else
            warn "vLLM $v < 0.24 - prompt context is ignored (set context_chars=0 or upgrade)"
        fi
    fi
else
    fail "$endpoint/v1/models unreachable - check host, service, firewall"
fi

# --- layer 4: install -----------------------------------------------------
section "4 install"
if [ -f "$BUILT" ]; then
    ok "build artifact present: $BUILT"
    if [ -f "$INSTALLED" ]; then
        if cmp -s "$BUILT" "$INSTALLED"; then
            ok "installed lib matches the build"
        else
            warn "installed $INSTALLED differs from build - sudo cmake --install build (workspace root), then restart fcitx5"
        fi
        n="$(nm -D --defined-only "$INSTALLED" 2>/dev/null | grep -c ior_engine_voice)"
        [ "$n" -ge 12 ] && ok "$n voice symbols exported (error channel included)" \
            || fail "only $n voice symbols - installed lib predates the 2026-11-07 fix"
    else
        fail "nothing installed at $INSTALLED"
    fi
else
    warn "no local build - skipping build/install comparison"
fi

# --- layer 5: runtime -----------------------------------------------------
section "5 runtime"
if pid="$(pgrep -x fcitx5 | head -1)" && [ -n "$pid" ]; then
    ok "fcitx5 running (pid $pid)"
    if command -v fcitx5-remote >/dev/null 2>&1; then
        cur="$(timeout 3 fcitx5-remote -n 2>/dev/null)"
        [ "$cur" = ior ] && ok "current input method: ior" \
            || warn "current input method: '${cur:-none}' (switch to ior, or focus a window first)"
    fi
    if journalctl --user -u fcitx5 --since '-2h' --no-pager 2>/dev/null \
        | grep -q 'asr model auto ->'; then
        ok "startup journal shows model auto resolution"
    else
        warn "no 'asr model auto' journal line in 2h - fcitx5 not restarted since install?"
    fi
    if journalctl --user -u fcitx5 --since '-2h' --no-pager 2>/dev/null \
        | grep -q 'voice: hotkey press'; then
        ok "hotkey hop journal anchor seen (X11 -> fcitx5 -> addon)"
    else
        warn "no hotkey journal line yet - press $(
            sed -n 's/.*hotkey *= *"\([^"]*\)".*/\1/p' "$CONFIG" 2>/dev/null | head -1
        ) in a focused window and re-run"
    fi
    if journalctl --user -u fcitx5 --since '-2h' --no-pager 2>/dev/null \
        | grep -q 'all ASR engines failed'; then
        warn "recent ASR failures in the journal - check layer 3 and timeout_ms"
    fi
else
    fail "fcitx5 not running"
fi

# --- layer 6: host-direct C ABI (opt-in) ----------------------------------
if [ "${1:-}" = "--full" ]; then
    section "6 cabi (host-direct driver, real transcription)"
    if [ ! -f "$CDYLIB" ]; then
        say "building release cdylib..."
        cargo build --release -p fcitx5-ior >/dev/null 2>&1 \
            || { fail "cargo build --release -p fcitx5-ior"; exit "$FAILS"; }
    fi
    if command -v python3 >/dev/null 2>&1; then
        "$ROOT/scripts/voice_cabi_driver.py" --engine "$CDYLIB" \
            --endpoint "$ASR_ENDPOINT" \
            || FAILS=$((FAILS + 1))
    else
        fail "python3 required for the C ABI driver"
    fi
else
    say
    say "tip: $0 --full also runs the host-direct C ABI driver"
fi

say
say "$FAILS failing check(s)"
exit "$FAILS"
