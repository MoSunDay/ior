//! Integration tests for personal lexicon persistence (`0600` atomic write),
//! inspectability, in-place editing/renaming, offline auto-annotation, and
//! dual-mechanism real-time hot-reload across `IorLexiconStoreC` and `IorEngineC`.

use std::ffi::{c_char, CStr, CString};
use std::fs;
use std::path::PathBuf;
use std::ptr;

use ior_engine::ffi::{
    ior_engine_candidate, ior_engine_free, ior_engine_process_key, ior_engine_reset,
};
use ior_engine::ffi_config::ior_engine_reload_config;
use ior_engine::ffi_host::ior_engine_new_with_dirs;
use ior_engine::ffi_lexicon::{
    ior_engine_lexicon_annotate, ior_engine_lexicon_count, ior_engine_lexicon_last_error,
    ior_engine_lexicon_list_tsv, ior_engine_lexicon_path, ior_engine_lexicon_remove,
    ior_engine_lexicon_set_enabled, ior_engine_lexicon_stats, ior_engine_lexicon_tags,
    ior_engine_lexicon_update, ior_engine_lexicon_upsert, ior_engine_reload_lexicon,
    ior_engine_sync_lexicon,
};
use ior_engine::ffi_lexicon_store::{
    ior_lexicon_store_add_alias, ior_lexicon_store_annotate, ior_lexicon_store_count,
    ior_lexicon_store_free, ior_lexicon_store_import_text, ior_lexicon_store_last_error,
    ior_lexicon_store_list_tsv, ior_lexicon_store_open, ior_lexicon_store_path,
    ior_lexicon_store_reload, ior_lexicon_store_remove, ior_lexicon_store_set_enabled,
    ior_lexicon_store_stats, ior_lexicon_store_tags, ior_lexicon_store_update,
    ior_lexicon_store_upsert,
};

fn read(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("no NUL")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ior-lex-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[test]
fn standalone_store_supports_inspect_edit_rename_annotate_and_0600_write() {
    let dir = temp_dir("store");
    let c_dir = cstr(&dir.to_string_lossy());
    unsafe {
        assert_eq!(ior_lexicon_store_count(ptr::null()), 0);
        assert_eq!(read(ior_lexicon_store_path(ptr::null())), "");

        let store = ior_lexicon_store_open(c_dir.as_ptr(), ptr::null());
        assert!(read(ior_lexicon_store_path(store)).ends_with("lexicon.tsv"));
        assert_eq!(ior_lexicon_store_count(store), 0);

        // Builtin core.tsv annotates "你好" and ASCII "Opencoder".
        assert!(read(ior_lexicon_store_annotate(store, cstr("你好").as_ptr())).contains("ni'hao"));
        assert_eq!(
            read(ior_lexicon_store_annotate(
                store,
                cstr("Opencoder").as_ptr()
            )),
            "opencoder"
        );

        // Upsert with blank pinyin auto-annotates cleanly.
        let rc = ior_lexicon_store_upsert(
            store,
            cstr("Opencoder").as_ptr(),
            cstr("").as_ptr(),
            cstr("欧鹏扣德").as_ptr(),
            cstr("AI|项目").as_ptr(),
            cstr("舰队控制台").as_ptr(),
            200,
            cstr("enabled,pinned,pinyin,voice_asr,voice_llm").as_ptr(),
        );
        assert_eq!(rc, 0, "err={}", read(ior_lexicon_store_last_error(store)));
        assert_eq!(ior_lexicon_store_count(store), 1);
        assert_eq!(read(ior_lexicon_store_tags(store)), "AI|项目");
        assert!(read(ior_lexicon_store_stats(store)).contains("total=1\tenabled=1"));

        // Inspectable search by alias / tag / query.
        let found = read(ior_lexicon_store_list_tsv(
            store,
            cstr("欧鹏").as_ptr(),
            cstr("AI").as_ptr(),
        ));
        assert!(found.contains("Opencoder\topencoder\t欧鹏扣德"), "{found}");

        // Editable: append alias, toggle enabled, and rename term cleanly.
        assert_eq!(
            ior_lexicon_store_add_alias(store, cstr("Opencoder").as_ptr(), cstr("欧朋").as_ptr()),
            0
        );
        assert_eq!(
            ior_lexicon_store_set_enabled(store, cstr("Opencoder").as_ptr(), 0),
            0
        );
        assert!(read(ior_lexicon_store_stats(store)).contains("total=1\tenabled=0"));

        let upd = ior_lexicon_store_update(
            store,
            cstr("Opencoder").as_ptr(),
            cstr("OpencoderFleet").as_ptr(),
            cstr("opencoder|ou'peng").as_ptr(),
            cstr("欧鹏扣德").as_ptr(),
            cstr("项目").as_ptr(),
            cstr("已改名").as_ptr(),
            300,
            cstr("enabled,pinyin,voice_asr,voice_llm").as_ptr(),
        );
        assert_eq!(upd, 0, "err={}", read(ior_lexicon_store_last_error(store)));
        let list = read(ior_lexicon_store_list_tsv(store, ptr::null(), ptr::null()));
        assert!(!list.contains("\nOpencoder\t"), "old term must be gone");
        assert!(list.contains("OpencoderFleet\topencoder|ou'peng"), "{list}");

        // Verify 0600 permissions on Unix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("lexicon.tsv"))
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Validation error keeps store intact.
        let bad = ior_lexicon_store_upsert(
            store,
            cstr("BadFlag").as_ptr(),
            cstr("bad").as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            100,
            cstr("enabled,bogus_flag").as_ptr(),
        );
        assert_eq!(bad, 1);
        assert!(read(ior_lexicon_store_last_error(store)).contains("unknown lexicon flag"));

        assert_eq!(ior_lexicon_store_reload(store), 0);
        assert_eq!(
            ior_lexicon_store_remove(store, cstr("OpencoderFleet").as_ptr()),
            0
        );
        assert_eq!(ior_lexicon_store_count(store), 0);
        ior_lexicon_store_free(store);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn live_engine_hot_reloads_external_edits_and_preserves_state_on_corrupt_file() {
    let dir = temp_dir("engine");
    let c_dir = cstr(&dir.to_string_lossy());
    let lex_path = dir.join("lexicon.tsv");

    // Seed an entry before engine startup.
    fs::write(
        &lex_path,
        "# ior lexicon v1\n仙盟问道\txian'meng'wen'dao\t先蒙问道\t游戏\t仙侠MMO\t200\tenabled,pinned,pinyin,voice_asr,voice_llm\n",
    )
    .expect("seed");

    unsafe {
        let engine = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), ptr::null());
        assert_eq!(ior_engine_lexicon_count(engine), 1);
        assert!(read(ior_engine_lexicon_path(engine)).ends_with("lexicon.tsv"));
        assert_eq!(read(ior_engine_lexicon_tags(engine)), "游戏");
        assert!(read(ior_engine_lexicon_stats(engine)).contains("pinned=1"));
        assert!(
            read(ior_engine_lexicon_annotate(engine, cstr("你好").as_ptr())).contains("ni'hao")
        );

        // External edit (simulating CLI / ior-settings / Vim) picked up via sync.
        let store = ior_lexicon_store_open(c_dir.as_ptr(), ptr::null());
        assert_eq!(
            ior_lexicon_store_upsert(
                store,
                cstr("Qwen3-ASR").as_ptr(),
                cstr("qwen'asr").as_ptr(),
                cstr("千问语音").as_ptr(),
                cstr("AI").as_ptr(),
                cstr("远端ASR").as_ptr(),
                150,
                cstr("").as_ptr(),
            ),
            0
        );
        ior_lexicon_store_free(store);

        assert_eq!(ior_engine_sync_lexicon(engine), 1);
        assert_eq!(ior_engine_lexicon_count(engine), 2);
        assert_eq!(ior_engine_sync_lexicon(engine), 0); // unchanged now

        // Corrupt hand-edit fails reload cleanly while keeping the 2 valid entries.
        fs::write(&lex_path, "# ior lexicon v9\nbroken\n").expect("corrupt");
        assert_eq!(ior_engine_reload_lexicon(engine), 1);
        assert!(read(ior_engine_lexicon_last_error(engine)).contains("unsupported lexicon header"));
        assert_eq!(ior_engine_lexicon_count(engine), 2);

        // Live edit + rename on engine persists cleanly back to disk.
        assert_eq!(
            ior_engine_lexicon_update(
                engine,
                cstr("Qwen3-ASR").as_ptr(),
                cstr("Qwen3-ASR-1.7B").as_ptr(),
                cstr("qwen'asr").as_ptr(),
                cstr("千问语音").as_ptr(),
                cstr("AI").as_ptr(),
                cstr("现网主引擎").as_ptr(),
                180,
                cstr("enabled,pinyin,voice_asr,voice_llm").as_ptr(),
            ),
            0
        );
        assert_eq!(
            ior_engine_lexicon_upsert(
                engine,
                cstr("测试词").as_ptr(),
                cstr("ce'shi'ci").as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                100,
                ptr::null(),
            ),
            0
        );
        assert_eq!(
            ior_engine_lexicon_set_enabled(engine, cstr("测试词").as_ptr(), 0),
            0
        );
        assert_eq!(
            ior_engine_lexicon_remove(engine, cstr("测试词").as_ptr()),
            0
        );

        // `ior_engine_reload_config` also refreshes lexicon from disk (D-Bus path).
        assert_eq!(ior_engine_reload_config(engine), 0);
        let list = read(ior_engine_lexicon_list_tsv(
            engine,
            cstr("Qwen3").as_ptr(),
            ptr::null(),
        ));
        assert!(list.contains("Qwen3-ASR-1.7B"), "{list}");
        ior_engine_free(engine);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn live_typing_reflects_supplement_edit_and_delete_in_real_time() {
    let dir = temp_dir("realtime");
    let c_dir = cstr(&dir.to_string_lossy());
    unsafe {
        let engine = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), ptr::null());

        // Initially typing "opencoder" yields no personal term.
        for b in b"opencoder" {
            ior_engine_process_key(engine, u32::from(*b));
        }
        assert_ne!(read(ior_engine_candidate(engine, 0)), "Opencoder");
        ior_engine_reset(engine);

        // External store adds "Opencoder" -> sync -> live typing yields it immediately.
        let store = ior_lexicon_store_open(c_dir.as_ptr(), ptr::null());
        assert_eq!(
            ior_lexicon_store_upsert(
                store,
                cstr("Opencoder").as_ptr(),
                cstr("opencoder").as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                200,
                cstr("enabled,pinned,pinyin,voice_asr,voice_llm").as_ptr(),
            ),
            0
        );
        assert_eq!(ior_engine_sync_lexicon(engine), 1);
        for b in b"opencoder" {
            ior_engine_process_key(engine, u32::from(*b));
        }
        assert_eq!(read(ior_engine_candidate(engine, 0)), "Opencoder");
        ior_engine_reset(engine);

        // Live edit/rename -> immediately reflected in candidates.
        assert_eq!(
            ior_lexicon_store_update(
                store,
                cstr("Opencoder").as_ptr(),
                cstr("OpencoderPro").as_ptr(),
                cstr("opencoder").as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                200,
                cstr("enabled,pinned,pinyin,voice_asr,voice_llm").as_ptr(),
            ),
            0
        );
        assert_eq!(ior_engine_sync_lexicon(engine), 1);
        for b in b"opencoder" {
            ior_engine_process_key(engine, u32::from(*b));
        }
        assert_eq!(read(ior_engine_candidate(engine, 0)), "OpencoderPro");
        ior_engine_reset(engine);

        // Delete -> immediately gone from candidates.
        assert_eq!(
            ior_lexicon_store_remove(store, cstr("OpencoderPro").as_ptr()),
            0
        );
        ior_lexicon_store_free(store);
        assert_eq!(ior_engine_sync_lexicon(engine), 1);
        for b in b"opencoder" {
            ior_engine_process_key(engine, u32::from(*b));
        }
        assert_ne!(read(ior_engine_candidate(engine, 0)), "OpencoderPro");

        ior_engine_free(engine);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn store_import_text_supports_dry_run_persist_and_live_sync() {
    let dir = temp_dir("import_text");
    let c_dir = cstr(&dir.to_string_lossy());
    let payload = "\u{FEFF}# Import\r\n- Opencoder\r\n1. Qwen3\r\n";
    unsafe {
        let engine = ior_engine_new_with_dirs(c_dir.as_ptr(), c_dir.as_ptr(), ptr::null());
        let store = ior_lexicon_store_open(c_dir.as_ptr(), ptr::null());

        // Dry-run previews 2 additions without persisting.
        let dry = read(ior_lexicon_store_import_text(
            store,
            cstr(payload).as_ptr(),
            cstr("skip").as_ptr(),
            cstr("bulk").as_ptr(),
            180,
            1,
        ));
        assert!(dry.contains("format=plain-wordlist"), "{dry}");
        assert!(dry.contains("added=2"), "{dry}");
        assert!(dry.contains("dry_run=1"), "{dry}");
        assert_eq!(ior_lexicon_store_count(store), 0);

        // Real import writes 0600 lexicon.tsv -> live engine sync picks it up immediately.
        let live = read(ior_lexicon_store_import_text(
            store,
            cstr(payload).as_ptr(),
            cstr("skip").as_ptr(),
            cstr("bulk").as_ptr(),
            180,
            0,
        ));
        assert!(live.contains("added=2"), "{live}");
        assert_eq!(ior_lexicon_store_count(store), 2);
        assert_eq!(ior_engine_sync_lexicon(engine), 1);
        assert_eq!(ior_engine_lexicon_count(engine), 2);

        // Invalid strategy reports error cleanly.
        let bad = read(ior_lexicon_store_import_text(
            store,
            cstr(payload).as_ptr(),
            cstr("invalid").as_ptr(),
            ptr::null(),
            0,
            0,
        ));
        assert!(bad.is_empty());
        assert!(read(ior_lexicon_store_last_error(store)).contains("invalid import strategy"));

        ior_lexicon_store_free(store);
        ior_engine_free(engine);
    }
    let _ = fs::remove_dir_all(&dir);
}
