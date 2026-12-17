#!/usr/bin/env bash
# ior voice doctor: layered diagnosis of the voice-input pipeline.
#
# Layers (each check prints [ ok ] / [WARN] / [FAIL] plus a hint):
#   1 config   - user config exists and carries the keys the engine needs
#   2 capture  - a recorder binary is resolvable (or a custom command set)
#   3 asr-net  - /v1/models answers and serves an audio-looking model,
#                plus the [llm] chat endpoint for the polish rounds
#   4 install  - installed libior.so matches the build, ABI v3 symbols
#                (17 voice symbols: toggle session + polish hotkey)
#   5 runtime  - fcitx5 runs the addon, startup journal anchors present
#   6 cabi     - (--full) host-direct C ABI driver incl. a real
#                press -> press (toggle) transcription roundtrip and the
#                error channel (ABI v3)
#
# Layers 1-5 are read-only: nothing here edits the config or restarts
# fcitx5. Layer 6 (--full) sends real audio to the ASR endpoint (and to
# the LLM when its endpoint answers), builds the cdylib if missing and
# runs the driver against a throwaway XDG_CONFIG_HOME under /tmp. Exit code =
# number of FAIL checks (0 = healthy; WARNs never fail; the layer-6
# driver counts as one check whatever its internal failure count).
#
# Usage: scripts/voice-doctor.sh [--full]
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OS_NAME="$(uname -s)"
if [ "$OS_NAME" = "Darwin" ]; then
    CONFIG="${IOR_CONFIG_DIR:-$HOME/Library/Application Support/ior}/config.toml"
    LEXICON="${IOR_DATA_DIR:-$HOME/Library/Application Support/ior}/lexicon.tsv"
    INSTALLED="$HOME/Library/Input Methods/ior.app/Contents/MacOS/ior"
    BUILT="$ROOT/crates/macos-imk/build/ior.app/Contents/MacOS/ior"
    CDYLIB="$ROOT/target/release/libior_engine.dylib"
else
    CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/fcitx5/ior/config.toml"
    LEXICON="${IOR_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/fcitx5/ior}/lexicon.tsv"
    INSTALLED=/usr/lib/x86_64-linux-gnu/fcitx5/libior.so
    # README builds at the workspace root; the CMake runbook builds under
    # crates/fcitx5-addon/cpp/build. Prefer whichever artifact is newer so the
    # install comparison follows the build that was actually installed.
    BUILT=""
    if [ -f "$ROOT/build/libior.so" ]; then
        BUILT="$ROOT/build/libior.so"
    fi
    CPP_BUILD="$ROOT/crates/fcitx5-addon/cpp/build/libior.so"
    if [ -f "$CPP_BUILD" ] && { [ -z "$BUILT" ] || [ "$CPP_BUILD" -nt "$BUILT" ]; }; then
        BUILT="$CPP_BUILD"
    fi
    CDYLIB="$ROOT/target/release/libior_engine.so"
fi
FAILS=0

say()  { printf '%s\n' "$*"; }
ok()   { say "[ ok ] $*"; }
warn() { say "[WARN] $*"; }
fail() { say "[FAIL] $*"; FAILS=$((FAILS + 1)); }

section() { say; say "== $1 =="; }

# First `key = value` line inside a named config section ("" when the
# section or key is absent). `want` is an awk regex for the section name.
section_value() {
    awk -v want="$1" -v key="$2" '
        /^\[/ { inside = ($0 ~ "^\\[" want "\\]") }
        inside && $0 ~ ("^[ \t]*" key "[ \t]*=") {
            sub(/^[^=]*=[ \t]*/, ""); gsub(/"/, "")
            sub(/[ \t]+#.*$/, ""); print; exit
        }
    ' "$CONFIG" 2>/dev/null
}

section_endpoint() { section_value "$1" endpoint; }

# Reports whether an API key is configured - "set via api_key" (written in
# the config) or "set via env $NAME" - without ever printing the value.
# `api_key` wins over `api_key_env`; $2 is the env default. The remaining
# arguments are the sections to read, first hit wins ($1 = the label).
key_state() {
    direct="" custom="" envname=""
    for sec in "${@:3}"; do
        [ -n "$direct" ] || direct="$(section_value "$sec" api_key)"
        [ -n "$custom" ] || custom="$(section_value "$sec" api_key_env)"
    done
    envname="${custom:-$2}"
    if [ -n "$direct" ]; then
        ok "$1 api key: set via api_key"
    elif [ -n "${!envname:-}" ]; then
        ok "$1 api key: set via env $envname"
    else
        warn "$1 api key: not set (no auth header) - the endpoint must allow anonymous requests"
    fi
}

# --- layer 1: config ------------------------------------------------------
section "1 config ($CONFIG)"
if [ ! -f "$CONFIG" ]; then
    fail "config missing - engine falls back to defaults (hotkey ctrl+grave, polish hotkey ctrl+1)"
    warn "template: copy from README or docs/NODE04-DEPLOY.md, then restart fcitx5"
else
    ok "config present"
    grep -Eq '^[ \t]*hotkey *= *"' "$CONFIG" 2>/dev/null \
        && ok "hotkey configured" \
        || warn "no [voice] hotkey line - default ctrl+grave applies"
    # ASR service: top-level [asr]; [llm.asr] is the deprecated alias.
    ASR_ENDPOINT="$(section_endpoint 'asr')"
    if [ -z "$ASR_ENDPOINT" ] && [ -n "$(section_endpoint 'llm\.asr')" ]; then
        ASR_ENDPOINT="$(section_endpoint 'llm\.asr')"
        warn "[llm.asr] is deprecated - move its keys to a top-level [asr] table"
    fi
    if [ -n "$ASR_ENDPOINT" ]; then
        case "$ASR_ENDPOINT" in
            https://*)
                if command -v curl >/dev/null 2>&1; then
                    ok "ASR endpoint is https:// ($ASR_ENDPOINT, via curl)"
                else
                    fail "https ASR endpoint configured but curl is not on PATH"
                fi
                ;;
            http://*)
                ok "ASR endpoint is http:// ($ASR_ENDPOINT)"
                ;;
            *)
                fail "ASR endpoint must start with http:// or https:// ($ASR_ENDPOINT)"
                ;;
        esac
    else
        warn "no [asr] endpoint line - default node02 applies"
    fi
    asr_model="$(section_value asr model)"
    asr_model="${asr_model:-$(section_value 'llm\.asr' model)}"
    if [ -z "$asr_model" ] || [ "$asr_model" = auto ]; then
        ok "asr model = auto (probes /v1/models at startup)"
    else
        warn "asr model = $asr_model (not auto) - a renamed server model needs a manual edit"
    fi
    if grep -Eq '^ *(hotkey_mode|release_action) *=' "$CONFIG" 2>/dev/null; then
        warn "hotkey_mode/release_action are no longer read - the hotkey is a \
toggle (press = start, press again = finish, Esc = cancel); remove the stale keys"
    else
        ok "no stale hold/toggle keys (hotkey is a toggle)"
    fi
    if [ -n "$(section_value llm live)" ] || [ -n "$(section_value llm surrounding_chars)" ]; then
        warn "llm.live / llm.surrounding_chars are no longer read - polish is \
switched with voice.polish_hotkey while recording; the cursor context \
never enters the prompt; remove the stale keys"
    else
        ok "no stale llm.live / llm.surrounding_chars keys"
    fi
    polish_hotkey="$(section_value voice polish_hotkey)"
    polish_hotkey="${polish_hotkey:-ctrl+1}"
    if [ "$polish_hotkey" = none ]; then
        ok "polish hotkey = none (raw transcripts; the LLM is never called)"
    else
        ok "polish hotkey: $polish_hotkey (press while recording to arm/disarm polish)"
    fi
    llm_enabled="$(section_value llm enabled)"
    if [ "$llm_enabled" = false ]; then
        warn "[llm] enabled = false - raw transcripts are committed; polish hotkey ($polish_hotkey) is inert"
    else
        ok "[llm] polish enabled (default; one round per recording, only when armed)"
        key_state llm IOR_LLM_API_KEY llm
    fi
    key_state asr IOR_ASR_API_KEY asr 'llm\.asr'
    CONTEXT_CHARS="$(sed -n 's/.*context_chars *= *\([0-9][0-9]*\).*/\1/p' "$CONFIG" | head -1)"
    CONTEXT_CHARS="${CONTEXT_CHARS:-0}"
    if [ "$CONTEXT_CHARS" -gt 0 ]; then
        ok "context_chars = $CONTEXT_CHARS (reserved; live re-transcription omits self-prompt)"
    else
        ok "context_chars = 0 (ASR prompt context off)"
    fi
fi

# --- layer 2: capture -----------------------------------------------------
section "1b personal lexicon ($LEXICON)"
if [ -f "$LEXICON" ]; then
    lex_entries="$(grep -Ev '^[[:space:]]*(#|$)' "$LEXICON" 2>/dev/null | wc -l | tr -d ' ')"
    if head -n 1 "$LEXICON" 2>/dev/null | grep -q '^# ior lexicon v1'; then
        ok "personal lexicon valid header ($lex_entries entry/entries)"
    else
        warn "personal lexicon missing '# ior lexicon v1' header ($LEXICON)"
    fi
    lex_mode="$(stat -c '%a' "$LEXICON" 2>/dev/null || stat -f '%Lp' "$LEXICON" 2>/dev/null || true)"
    [ "$lex_mode" = "600" ] && ok "personal lexicon permissions: 0600" \
        || warn "personal lexicon permissions are ${lex_mode:-unknown} (recommended: chmod 600 $LEXICON)"
else
    ok "personal lexicon not created yet (add via ior-settings --page lexicon or ior-lex add)"
fi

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
    if [ "$OS_NAME" = "Darwin" ]; then
        ok "native AVAudioEngine capture active inside ior.app (capture_command auto)"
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
fi


# --- layer 3: asr endpoint ------------------------------------------------
section "3 asr-net"
# Layer 1 resolved the endpoint ([asr], or the deprecated [llm.asr]).
ASR_ENDPOINT="${ASR_ENDPOINT:-http://node02:8000/v1/audio/transcriptions}"
models_url_of() {
    case "$1" in
        */v1/*) printf '%s/v1/models\n' "${1%%/v1/*}" ;;
        *) printf '%s\n' "$1" | sed -n 's#^\(https\?://[^/]*\).*#\1/v1/models#p' ;;
    esac
}
asr_models="$(models_url_of "$ASR_ENDPOINT")"
asr_models="${asr_models:-http://node02:8000/v1/models}"
endpoint="${asr_models%/v1/models}"
asr_curl_extra=()
case "$asr_models" in http://*) asr_curl_extra=(--noproxy '*') ;; esac
if body="$(curl "${asr_curl_extra[@]}" -sf -m 4 "$asr_models" 2>/dev/null)"; then
    ok "$asr_models answers"
    if printf '%s' "$body" | grep -Eqi '"id"[^,]*(whisper|asr|sensevoice|paraformer)'; then
        model="$(printf '%s' "$body" | grep -Eoi '"id"[^,]*(whisper|asr|sensevoice|paraformer)[^,"]*' | head -1)"
        ok "audio model served: $model"
    else
        fail "no audio-looking model id in /v1/models - asr model auto cannot resolve"
    fi
    if [ "${CONTEXT_CHARS:-0}" -gt 0 ]; then
        v="$(curl --noproxy '*' -sf -m 4 "$endpoint/version" 2>/dev/null | tr -d '\r\n"' | head -c 40)"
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

# The LLM chat endpoint drives the polish rounds (one per recording,
# only when armed with the polish hotkey). Its failure never blocks voice
# input (the raw transcript is committed), so this is a warning, not a FAIL.
LLM_ENDPOINT="$(section_endpoint 'llm')"
LLM_ENDPOINT="${LLM_ENDPOINT:-http://node04:8081/v1/chat/completions}"
LLM_MODEL="$(section_value llm model)"
LLM_MODEL="${LLM_MODEL:-Qwen3.8-27B}"
LLM_NO_THINK="$(section_value llm disable_thinking)"
LLM_USABLE=0
llm_models="$(models_url_of "$LLM_ENDPOINT")"
llm_curl_extra=()
case "$llm_models" in http://*) llm_curl_extra=(--noproxy '*') ;; esac
if [ -n "$llm_models" ] && curl "${llm_curl_extra[@]}" -sf -m 4 "$llm_models" >/dev/null 2>&1; then
    ok "$llm_models answers (llm polish rounds)"
    LLM_USABLE=1
else
    warn "${llm_models:-$LLM_ENDPOINT} unreachable - voice still commits raw transcripts"
fi

# --- layer 4: install -----------------------------------------------------
section "4 install"
if [ "$OS_NAME" = "Darwin" ]; then
    if [ -x "$INSTALLED" ]; then
        ok "macOS input method installed: $HOME/Library/Input Methods/ior.app"
    else
        fail "ior.app not installed at $HOME/Library/Input Methods/ior.app (run crates/macos-imk/scripts/build-macos.sh --install)"
    fi
elif [ -f "$BUILT" ]; then
    ok "build artifact present: $BUILT"
    if [ -f "$INSTALLED" ]; then
        if cmp -s "$BUILT" "$INSTALLED"; then
            ok "installed lib matches the build"
        else
            warn "installed $INSTALLED differs from build - sudo cmake --install build (workspace root), then restart fcitx5"
        fi
        n="$(nm -D --defined-only "$INSTALLED" 2>/dev/null | grep -c ior_engine_voice)"
        [ "$n" -ge 17 ] && ok "$n voice symbols exported (17 = ABI v3 + polish hotkey)" \
            || fail "only $n voice symbols - installed lib predates the polish hotkey (17 expected)"
        if nm -D --defined-only "$INSTALLED" 2>/dev/null \
            | grep -q 'ior_engine_voice_start\>'; then
            ok "ABI v3 toggle session symbols present (voice_start/voice_finish)"
        else
            fail "ior_engine_voice_start missing - installed lib predates ABI v3"
        fi
        if nm -D --defined-only "$INSTALLED" 2>/dev/null \
            | grep -qw ior_engine_voice_polish \
            && nm -D --defined-only "$INSTALLED" 2>/dev/null \
            | grep -qw ior_engine_voice_polish_armed; then
            ok "polish hotkey ABI symbols present (voice_polish/voice_polish_armed)"
        else
            fail "ior_engine_voice_polish/_armed missing - install the current build, then restart fcitx5"
        fi
        if nm -D --defined-only "$INSTALLED" 2>/dev/null \
            | grep -qw ior_engine_reload_lexicon; then
            ok "personal lexicon ABI symbols present in installed lib"
        else
            warn "installed $INSTALLED predates personal lexicon symbols - rebuild & sudo cmake --install"
        fi
    else
        fail "nothing installed at $INSTALLED"
    fi
else
    warn "no local build - skipping build/install comparison"
fi

# --- layer 5: runtime -----------------------------------------------------
section "5 runtime"
if [ "$OS_NAME" = "Darwin" ]; then
    if pid="$(pgrep -x ior | head -1)" && [ -n "$pid" ]; then
        ok "ior IMK server running (pid $pid)"
    else
        warn "ior IMK server not running yet (select 'ior 拼音' from the menu bar input switcher)"
    fi
elif pid="$(pgrep -x fcitx5 | head -1)" && [ -n "$pid" ]; then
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
        ok "hotkey press journal anchor seen (X11 -> fcitx5 -> addon)"
    else
        warn "no hotkey journal line yet - tap $(
            sed -n 's/^[ \t]*hotkey *= *"\([^"]*\)".*/\1/p' "$CONFIG" 2>/dev/null | head -1
        ) in a focused window (start, then finish) and re-run"
    fi
    if journalctl --user -u fcitx5 --since '-2h' --no-pager 2>/dev/null \
        | grep -q 'all ASR engines failed'; then
        warn "recent ASR failures in the journal - check layer 3 and timeout_ms"
    fi
else
    fail "fcitx5 not running"
fi

# --- layer 5b: full-duplex TTS & AEC readiness -----------------------------
section "5b full-duplex (TTS / playback / AEC / C ABI)"
if [ "$OS_NAME" = "Linux" ]; then
    if [ -f /usr/lib/x86_64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so ] \
        || [ -f /usr/lib/aarch64-linux-gnu/pipewire-0.3/libpipewire-module-echo-cancel.so ] \
        || [ -f /usr/lib64/pipewire-0.3/libpipewire-module-echo-cancel.so ] \
        || [ -f /usr/lib/pipewire-0.3/libpipewire-module-echo-cancel.so ]; then
        ok "PipeWire module-echo-cancel present"
    else
        warn "PipeWire module-echo-cancel not found (full-duplex degrades to pure-Rust software NLMS AEC)"
    fi
    if [ -f /usr/lib/x86_64-linux-gnu/spa-0.2/aec/libspa-aec-webrtc.so ] \
        || [ -f /usr/lib/aarch64-linux-gnu/spa-0.2/aec/libspa-aec-webrtc.so ] \
        || [ -f /usr/lib64/spa-0.2/aec/libspa-aec-webrtc.so ] \
        || [ -f /usr/lib/spa-0.2/aec/libspa-aec-webrtc.so ]; then
        ok "PipeWire SPA WebRTC AEC plugin present"
    else
        warn "PipeWire libspa-aec-webrtc.so not found (using software NLMS AEC)"
    fi
    if command -v pw-play >/dev/null 2>&1 || command -v paplay >/dev/null 2>&1 || command -v aplay >/dev/null 2>&1; then
        ok "audio playback CLI present ($(command -v pw-play || command -v paplay || command -v aplay))"
    else
        warn "no Linux audio playback CLI (pw-play/paplay/aplay) on PATH"
    fi
fi
TTS_FOUND=""
for bin in sherpa-onnx-offline-tts piper espeak-ng espeak say; do
    if command -v "$bin" >/dev/null 2>&1; then
        TTS_FOUND="${TTS_FOUND:+$TTS_FOUND, }$bin"
    fi
done
if [ -n "$TTS_FOUND" ]; then
    ok "local TTS backend(s) on PATH: $TTS_FOUND"
else
    warn "no local TTS CLI on PATH (configure [tts].endpoint or install espeak-ng/piper/sherpa-onnx)"
fi
if [ -f "$CDYLIB" ]; then
    dup_syms=0
    for sym in ior_engine_opencoder_duplex_enabled ior_engine_opencoder_tts_playing \
               ior_engine_opencoder_barge_in_count ior_engine_opencoder_aec_mode \
               ior_engine_opencoder_tts_text; do
        if nm -D --defined-only "$CDYLIB" 2>/dev/null | grep -qw "$sym"; then
            dup_syms=$((dup_syms + 1))
        fi
    done
    [ "$dup_syms" -eq 5 ] && ok "full-duplex C ABI v3 symbols present in $CDYLIB (5/5)" \
        || warn "only $dup_syms/5 full-duplex C ABI symbols in $CDYLIB (rebuild release ior-ffi)"
fi

# --- layer 6: host-direct C ABI (opt-in) ----------------------------------
if [ "${1:-}" = "--full" ]; then
    section "6 cabi (host-direct driver, real transcription)"
    if [ ! -f "$CDYLIB" ]; then
        say "building release cdylib..."
        (cd "$ROOT" && cargo build --release -p ior-ffi) >/dev/null 2>&1 \
            || { fail "cargo build --release -p ior-ffi"; exit "$FAILS"; }
    fi
    if command -v python3 >/dev/null 2>&1; then
        set -- --engine "$CDYLIB" --endpoint "$ASR_ENDPOINT"
        if [ "$LLM_USABLE" = 1 ]; then
            set -- "$@" --llm-endpoint "$LLM_ENDPOINT" --llm-model "$LLM_MODEL"
            [ "$LLM_NO_THINK" = true ] && set -- "$@" --llm-disable-thinking
        fi
        "$ROOT/scripts/voice_cabi_driver.py" "$@" || FAILS=$((FAILS + 1))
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
