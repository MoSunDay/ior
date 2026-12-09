"""Unit tests for `scripts/ior_settings_backend.py` (hermetic temp config dir)."""

import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SCRIPTS_DIR))

from ior_settings_backend import ConfigStoreBackend, ModelSettings  # noqa: E402


class ConfigStoreBackendTest(unittest.TestCase):
    def test_roundtrip_validation_and_default_prompt_restore(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ior-settings-test-") as tmp:
            cfg_file = Path(tmp) / "config.toml"
            cfg_file.write_text(
                "# user comment\n[voice]\nhotkey = \"ctrl+grave\"\n",
                encoding="utf-8",
            )
            with ConfigStoreBackend(config_dir=tmp) as store:
                self.assertEqual(Path(store.config_path), cfg_file)
                builtin = store.default_system_prompt()
                self.assertIn("语音润色助手", builtin)

                initial = store.load()
                self.assertEqual(initial.llm_system_prompt, builtin)

                custom_prompt = "规则一：精简口语。\n规则二：保留专业术语。"
                rc, err = store.save_model(
                    ModelSettings(
                        asr_endpoint="https://asr.example.com/v1/audio/transcriptions",
                        asr_model="whisper-1",
                        asr_api_key="sk-asr-demo",
                        llm_endpoint="https://llm.example.com/v1/chat/completions",
                        llm_model="qwen3",
                        llm_api_key="sk-llm-demo",
                        llm_system_prompt=custom_prompt,
                    )
                )
                self.assertEqual(rc, 0, err)
                self.assertEqual(err, "")

                loaded = store.reload()
                self.assertEqual(
                    loaded.asr_endpoint,
                    "https://asr.example.com/v1/audio/transcriptions",
                )
                self.assertEqual(loaded.asr_model, "whisper-1")
                self.assertEqual(loaded.asr_api_key, "sk-asr-demo")
                self.assertEqual(
                    loaded.llm_endpoint,
                    "https://llm.example.com/v1/chat/completions",
                )
                self.assertEqual(loaded.llm_model, "qwen3")
                self.assertEqual(loaded.llm_api_key, "sk-llm-demo")
                self.assertEqual(loaded.llm_system_prompt, custom_prompt)

                # File mode is 0600 and user comments / other sections survive.
                mode = stat.S_IMODE(os.stat(cfg_file).st_mode)
                self.assertEqual(mode, 0o600)
                raw = cfg_file.read_text(encoding="utf-8")
                self.assertIn("# user comment", raw)
                self.assertIn('hotkey = "ctrl+grave"', raw)

                # Invalid URL is rejected with rc=1 and a clear message.
                bad_rc, bad_err = store.save_model(
                    ModelSettings(
                        asr_endpoint="ftp://bad-scheme",
                        asr_model="whisper-1",
                        asr_api_key="",
                        llm_endpoint="https://llm.example.com/v1/chat/completions",
                        llm_model="qwen3",
                        llm_api_key="",
                        llm_system_prompt="",
                    )
                )
                self.assertEqual(bad_rc, 1)
                self.assertTrue(bad_err)

                # Blank prompt restores the built-in system prompt cleanly.
                rc2, err2 = store.save_model(
                    ModelSettings(
                        asr_endpoint="http://node02:8000/v1/audio/transcriptions",
                        asr_model="auto",
                        asr_api_key="",
                        llm_endpoint="http://node04:8081/v1/chat/completions",
                        llm_model="Qwen3.8-27B",
                        llm_api_key="",
                        llm_system_prompt="   \n ",
                    )
                )
                self.assertEqual(rc2, 0, err2)
                self.assertEqual(store.reload().llm_system_prompt, builtin)


if __name__ == "__main__":
    unittest.main()
