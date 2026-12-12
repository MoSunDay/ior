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

    def test_dict_packs_and_personal_lexicon_page_backend(self) -> None:
        from ior_lexicon_backend import (
            annotate_term,
            build_entry_flags,
            close_lexicon_store,
            export_tsv_text,
            format_scope_badges,
            format_size_human,
            import_text,
            list_entries,
            open_lexicon_store,
            remove_entry,
            set_entry_enabled,
            update_entry,
            upsert_entry,
        )
        from ior_lexicon_page import format_stats_summary, toggle_pack_layer

        self.assertEqual(format_scope_badges("enabled,pinyin,voice_asr,voice_llm"), "拼·语·润")
        self.assertEqual(format_scope_badges("none"), "停用")
        self.assertEqual(format_size_human(0), "未安装")
        self.assertEqual(format_size_human(2048), "2.0 KB")
        self.assertEqual(
            toggle_pack_layer(["core.ior"], "domain-it-ai.ior", True),
            ["core.ior", "domain-it-ai.ior"],
        )
        self.assertEqual(
            toggle_pack_layer(["core.ior", "domain-it-ai.ior"], "domain-it-ai.ior", False),
            ["core.ior"],
        )

        with tempfile.TemporaryDirectory(prefix="ior-settings-lex-") as tmp:
            cfg_dir = Path(tmp) / "cfg"
            data_dir = Path(tmp) / "data"
            cfg_dir.mkdir()
            data_dir.mkdir()
            (data_dir / "core.ior").write_bytes(b"IOR-CORE")
            (data_dir / "domain-it-ai.ior").write_bytes(b"IOR-ITAI")
            (cfg_dir / "config.toml").write_text("# keep me\n", encoding="utf-8")

            with ConfigStoreBackend(config_dir=str(cfg_dir)) as cfg_store:
                self.assertEqual(cfg_store.dict_layers(), ["core.ior"])
                packs = cfg_store.available_dict_packs(data_dir=str(data_dir))
                by_name = {p["name"]: p for p in packs}
                self.assertIn("domain-it-ai.ior", by_name)
                self.assertFalse(by_name["domain-it-ai.ior"]["enabled"])

                rc, err = cfg_store.save_dict_layers(["core.ior", "domain-it-ai.ior"])
                self.assertEqual(rc, 0, err)
                self.assertEqual(cfg_store.dict_layers(), ["core.ior", "domain-it-ai.ior"])
                raw_cfg = (cfg_dir / "config.toml").read_text(encoding="utf-8")
                self.assertIn("# keep me", raw_cfg)
                self.assertIn("domain-it-ai.ior", raw_cfg)
                self.assertEqual(stat.S_IMODE(os.stat(cfg_dir / "config.toml").st_mode), 0o600)

                bad_rc, _ = cfg_store.save_dict_layers([])
                self.assertEqual(bad_rc, 1)

            lex_store = open_lexicon_store(data_dir=str(data_dir))
            try:
                cands, _ = annotate_term(lex_store, "Opencoder")
                self.assertEqual(cands, ["opencoder"])
                flags = build_entry_flags(True, True, False, True, True, True)
                rc, err = upsert_entry(
                    lex_store, "Opencoder", "", "欧鹏扣德", "AI", "编排控制台", 200, flags
                )
                self.assertEqual(rc, 0, err)
                rc, err = update_entry(
                    lex_store,
                    "Opencoder",
                    "OpencoderFleet",
                    "opencoder",
                    "欧鹏扣德",
                    "AI",
                    "编排控制台",
                    250,
                    flags,
                )
                self.assertEqual(rc, 0, err)
                self.assertEqual(len(list_entries(lex_store, query="OpencoderFleet")), 1)
                self.assertIn("OpencoderFleet", export_tsv_text(lex_store))
                rc, _ = set_entry_enabled(lex_store, "OpencoderFleet", False)
                self.assertEqual(rc, 0)
                rep, _ = import_text(lex_store, "- Qwen3\n", strategy="skip", dry_run=False)
                self.assertIn("added=1", rep)
                self.assertIn("共 2 条个人词条", format_stats_summary({"total": 2, "enabled": 1}))
                rc, _ = remove_entry(lex_store, "OpencoderFleet")
                self.assertEqual(rc, 0)
            finally:
                close_lexicon_store(lex_store)


if __name__ == "__main__":
    unittest.main()
