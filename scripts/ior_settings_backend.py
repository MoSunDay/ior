"""Shared backend for the standalone Linux `ior-settings` GUI.

Bridges directly to Rust's `ior_config_store_*` C ABI inside `libior_engine.so`
so schema validation, comment-preserving TOML patching, 0600 atomic writes, and
the built-in polish system prompt stay single-sourced with the engine, then
notifies the running `ior-daemon` over `$XDG_RUNTIME_DIR/ior-daemon.sock`
(with fallback to legacy `fcitx5` D-Bus `ReloadAddonConfig("ior")`)
for instant hot-reload without restarting the input method daemon.
"""

from __future__ import annotations

import ctypes
from dataclasses import dataclass
import glob
import os
from pathlib import Path
import socket
import subprocess
from typing import Optional, Tuple


@dataclass
class ModelSettings:
    asr_endpoint: str
    asr_model: str
    asr_api_key: str
    llm_endpoint: str
    llm_model: str
    llm_api_key: str
    llm_system_prompt: str


def find_engine_lib(explicit: Optional[str] = None) -> Path:
    """Locates `libior_engine.so` from env override, installed paths, or repo."""
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    env_lib = os.environ.get("IOR_ENGINE_LIB", "").strip()
    if env_lib:
        candidates.append(Path(env_lib))

    here = Path(__file__).resolve().parent
    # Repo tree checkout (`scripts/ior_settings_backend.py` -> `target/...`).
    candidates.append(here.parent / "target" / "release" / "libior_engine.so")
    candidates.append(here.parent / "target" / "debug" / "libior_engine.so")
    # Installed layout (`/usr/share/ior` -> `/usr/lib/<arch>/ior/libior_engine.so`).
    for pattern in (
        "/usr/lib/*/ior/libior_engine.so",
        "/usr/lib64/ior/libior_engine.so",
        "/usr/lib/ior/libior_engine.so",
        "/usr/local/lib/*/ior/libior_engine.so",
        "/usr/local/lib/ior/libior_engine.so",
    ):
        for match in sorted(glob.glob(pattern)):
            candidates.append(Path(match))

    for path in candidates:
        if path.is_file():
            return path
    tried = ", ".join(str(p) for p in candidates)
    raise FileNotFoundError(f"libior_engine.so not found (checked: {tried})")


def _bind_lib(path: Path) -> ctypes.CDLL:
    lib = ctypes.CDLL(str(path))
    c_void_p = ctypes.c_void_p
    c_char_p = ctypes.c_char_p
    c_int32 = ctypes.c_int32

    lib.ior_config_store_open.argtypes = [c_char_p]
    lib.ior_config_store_open.restype = c_void_p
    lib.ior_config_store_free.argtypes = [c_void_p]
    lib.ior_config_store_free.restype = None
    lib.ior_config_store_reload.argtypes = [c_void_p]
    lib.ior_config_store_reload.restype = c_int32

    for getter in (
        "ior_config_store_path",
        "ior_config_store_last_error",
        "ior_config_store_asr_endpoint",
        "ior_config_store_asr_model",
        "ior_config_store_asr_api_key",
        "ior_config_store_llm_endpoint",
        "ior_config_store_llm_model",
        "ior_config_store_llm_api_key",
        "ior_config_store_llm_system_prompt",
    ):
        fn = getattr(lib, getter)
        fn.argtypes = [c_void_p]
        fn.restype = c_char_p

    lib.ior_engine_config_default_llm_system_prompt.argtypes = []
    lib.ior_engine_config_default_llm_system_prompt.restype = c_char_p

    lib.ior_config_store_save_model.argtypes = [c_void_p] + [c_char_p] * 7
    lib.ior_config_store_save_model.restype = c_int32
    lib.ior_config_store_dict_layers.argtypes = [c_void_p]
    lib.ior_config_store_dict_layers.restype = c_char_p
    lib.ior_config_store_save_dict_layers.argtypes = [c_void_p, c_char_p]
    lib.ior_config_store_save_dict_layers.restype = c_int32
    lib.ior_config_store_available_dict_packs.argtypes = [c_void_p, c_char_p]
    lib.ior_config_store_available_dict_packs.restype = c_char_p
    return lib


def _decode(raw: Optional[bytes]) -> str:
    return raw.decode("utf-8", errors="replace") if raw else ""


class ConfigStoreBackend:
    """Thin Python wrapper around Rust `IorConfigStoreC`."""

    def __init__(
        self,
        config_dir: Optional[str] = None,
        lib_path: Optional[str] = None,
    ) -> None:
        self.lib_path = find_engine_lib(lib_path)
        self._lib = _bind_lib(self.lib_path)
        c_dir = config_dir.encode("utf-8") if config_dir else None
        self._handle = self._lib.ior_config_store_open(c_dir)
        if not self._handle:
            raise RuntimeError("ior_config_store_open returned NULL")

    def close(self) -> None:
        if getattr(self, "_handle", None):
            self._lib.ior_config_store_free(self._handle)
            self._handle = None

    def __enter__(self) -> "ConfigStoreBackend":
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()

    @property
    def config_path(self) -> str:
        return _decode(self._lib.ior_config_store_path(self._handle))

    def default_system_prompt(self) -> str:
        return _decode(self._lib.ior_engine_config_default_llm_system_prompt())

    def load(self) -> ModelSettings:
        h = self._handle
        return ModelSettings(
            asr_endpoint=_decode(self._lib.ior_config_store_asr_endpoint(h)),
            asr_model=_decode(self._lib.ior_config_store_asr_model(h)),
            asr_api_key=_decode(self._lib.ior_config_store_asr_api_key(h)),
            llm_endpoint=_decode(self._lib.ior_config_store_llm_endpoint(h)),
            llm_model=_decode(self._lib.ior_config_store_llm_model(h)),
            llm_api_key=_decode(self._lib.ior_config_store_llm_api_key(h)),
            llm_system_prompt=_decode(
                self._lib.ior_config_store_llm_system_prompt(h)
            ),
        )

    def reload(self) -> ModelSettings:
        self._lib.ior_config_store_reload(self._handle)
        return self.load()

    def save_model(self, settings: ModelSettings) -> Tuple[int, str]:
        """Validates and persists `settings`. Returns `(rc, error_message)`."""
        rc = int(
            self._lib.ior_config_store_save_model(
                self._handle,
                settings.asr_endpoint.encode("utf-8"),
                settings.asr_model.encode("utf-8"),
                settings.asr_api_key.encode("utf-8"),
                settings.llm_endpoint.encode("utf-8"),
                settings.llm_model.encode("utf-8"),
                settings.llm_api_key.encode("utf-8"),
                settings.llm_system_prompt.encode("utf-8"),
            )
        )
        err = _decode(self._lib.ior_config_store_last_error(self._handle))
        return rc, err

    def dict_layers(self) -> list[str]:
        raw = _decode(self._lib.ior_config_store_dict_layers(self._handle))
        return [part.strip() for part in raw.split("|") if part.strip()]

    def save_dict_layers(self, layers: list[str]) -> Tuple[int, str]:
        joined = "|".join(p.strip() for p in layers if p.strip())
        rc = int(
            self._lib.ior_config_store_save_dict_layers(
                self._handle, joined.encode("utf-8")
            )
        )
        err = _decode(self._lib.ior_config_store_last_error(self._handle))
        return rc, err

    def available_dict_packs(
        self, data_dir: Optional[str] = None
    ) -> list[dict[str, object]]:
        c_dir = data_dir.encode("utf-8") if data_dir else None
        raw = _decode(
            self._lib.ior_config_store_available_dict_packs(self._handle, c_dir)
        )
        packs: list[dict[str, object]] = []
        for line in raw.splitlines():
            cols = line.split("\t")
            if len(cols) < 4:
                continue
            packs.append(
                {
                    "name": cols[0],
                    "size_bytes": int(cols[1]) if cols[1].isdigit() else 0,
                    "enabled": cols[2] == "1",
                    "path": cols[3],
                }
            )
        return packs


def ior_daemon_socket_path() -> Path:
    """Resolves `$XDG_RUNTIME_DIR/ior-daemon.sock` (fallback `/tmp/ior-daemon-<uid>.sock`)."""
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    if runtime_dir:
        return Path(runtime_dir) / "ior-daemon.sock"
    return Path(f"/tmp/ior-daemon-{os.getuid()}.sock")


def reload_ior_daemon(sock_path: Optional[Path] = None) -> Tuple[bool, str]:
    """Asks the running standalone `ior-daemon` to hot-reload config/lexicon via Unix IPC."""
    path = sock_path or ior_daemon_socket_path()
    if not path.exists():
        return False, f"ior-daemon socket not found: {path}"
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(2.0)
            sock.connect(str(path))
            sock.sendall(b"reload\n")
            reply = sock.recv(4096).decode("utf-8", errors="replace").strip()
            if '"ok":true' in reply:
                return True, ""
            return False, reply or "empty reply from ior-daemon"
    except OSError as exc:
        return False, str(exc)


def reload_fcitx5_addon(addon: str = "ior") -> Tuple[bool, str]:
    """Hot-reloads `ior-daemon` first, falling back to legacy fcitx5 D-Bus if absent."""
    ok, daemon_err = reload_ior_daemon()
    if ok:
        return True, ""
    try:
        from gi.repository import Gio, GLib  # type: ignore

        bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        bus.call_sync(
            "org.fcitx.Fcitx5",
            "/controller",
            "org.fcitx.Fcitx.Controller1",
            "ReloadAddonConfig",
            GLib.Variant("(s)", (addon,)),
            None,
            Gio.DBusCallFlags.NONE,
            3000,
            None,
        )
        return True, ""
    except Exception as exc:  # noqa: BLE001 - fallback to gdbus CLI
        try:
            proc = subprocess.run(
                [
                    "gdbus",
                    "call",
                    "--session",
                    "--dest",
                    "org.fcitx.Fcitx5",
                    "--object-path",
                    "/controller",
                    "--method",
                    "org.fcitx.Fcitx.Controller1.ReloadAddonConfig",
                    addon,
                ],
                capture_output=True,
                text=True,
                timeout=3,
                check=False,
            )
            if proc.returncode == 0:
                return True, ""
            return False, f"{daemon_err}; {(proc.stderr or str(exc)).strip()}"
        except Exception as cli_exc:  # noqa: BLE001
            return False, f"{daemon_err}; {cli_exc}"
