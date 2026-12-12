//! Integration tests for `dict-tools lex merge`, `backup`, and `restore` (`06-3`),
//! including strict assertions that backups NEVER contain API keys, tokens, or
//! embedded URL credentials.

use std::fs;
use std::path::PathBuf;

use dict_tools::cli;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ior-lex-sync-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn lex_merge_supports_three_way_sync_and_dry_run() {
    let dir = temp_dir("merge");
    let base = dir.join("base.tsv");
    let local = dir.join("local.tsv");
    let remote = dir.join("remote.tsv");

    fs::write(
        &base,
        "# ior lexicon v1\n\
         Opencoder\topencoder\t欧鹏扣德\tAI\t\t100\tenabled,pinyin,voice_asr,voice_llm\n\
         已删词\tyi'shan'ci\t\t\t\t100\tenabled,pinyin,voice_asr,voice_llm\n",
    )
    .unwrap();
    fs::write(
        &local,
        "# ior lexicon v1\n\
         Opencoder\topencoder\t欧鹏扣德\tAI|Linux\t编排控制台\t100\tenabled,pinyin,voice_asr,voice_llm\n",
    )
    .unwrap();
    fs::write(
        &remote,
        "# ior lexicon v1\n\
         Opencoder\topencoder\t欧朋扣得|欧鹏扣德\tAI|macOS\t\t100\tenabled,pinyin,voice_asr,voice_llm\n\
         新词\txin'ci\t\t同步\t远端新增\t100\tenabled,pinyin,voice_asr,voice_llm\n\
         已删词\tyi'shan'ci\t\t\t\t100\tenabled,pinyin,voice_asr,voice_llm\n",
    )
    .unwrap();

    let local_s = local.to_string_lossy().into_owned();
    let remote_s = remote.to_string_lossy().into_owned();
    let base_s = base.to_string_lossy().into_owned();

    // Dry-run does not modify local.tsv.
    let before = fs::read_to_string(&local).unwrap();
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "merge",
                &remote_s,
                "--base",
                &base_s,
                "--dry-run",
                "--lexicon",
                &local_s,
                "--no-reload",
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let dry_report = String::from_utf8(out).unwrap();
    assert!(dry_report.contains("+1 added"), "{dry_report}");
    assert!(dry_report.contains("-1 deleted"), "{dry_report}");
    assert_eq!(fs::read_to_string(&local).unwrap(), before);

    // Apply 3-way merge.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "merge",
                &remote_s,
                "--base",
                &base_s,
                "--lexicon",
                &local_s,
                "--no-reload",
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let merged = fs::read_to_string(&local).unwrap();
    assert!(merged.contains("新词"), "{merged}");
    assert!(
        !merged.contains("已删词"),
        "deletion must propagate: {merged}"
    );
    assert!(merged.contains("欧朋扣得|欧鹏扣德"), "{merged}");
    assert!(merged.contains("AI|Linux|macOS"), "{merged}");
    assert!(merged.contains("编排控制台"), "{merged}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lex_backup_strips_all_credentials_and_restore_merges_without_clobbering() {
    let dir = temp_dir("backup");
    let lex_a = dir.join("lexicon.tsv");
    let userdb_a = dir.join("userdb.tsv");
    let cfg_a = dir.join("config.toml");
    let bundle = dir.join("ior-backup.bundle");

    fs::write(
        &lex_a,
        "# ior lexicon v1\n\
         仙盟问道\txian'meng'wen'dao\t先蒙问道\t项目\tMMO\t200\tenabled,pinned,pinyin,voice_asr,voice_llm\n",
    )
    .unwrap();
    fs::write(&userdb_a, "# ior userdb v1\nzi'xue\t自学词\t7\n").unwrap();
    fs::write(
        &cfg_a,
        "# normal comment\n\
         # secret comment Bearer super-secret-jwt\n\
         [asr]\n\
         endpoint = \"https://alice:hunter2@asr.example.com/v1/audio/transcriptions\"\n\
         model = \"Qwen3-ASR\"\n\
         api_key = \"sk-asr-do-not-leak-999\"\n\
         \n\
         [llm]\n\
         endpoint = \"http://node04:8081/v1/chat/completions\"\n\
         model = \"Qwen3.8-27B\"\n\
         api_key = \"sk-llm-super-secret-888\"\n\
         auth_token = \"ghp_never_export_this\"\n",
    )
    .unwrap();

    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "backup",
                bundle.to_str().unwrap(),
                "--lexicon",
                lex_a.to_str().unwrap(),
                "--userdb",
                userdb_a.to_str().unwrap(),
                "--config",
                cfg_a.to_str().unwrap(),
                "--no-reload",
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );

    // Security assertions: 0600 mode AND zero credential leakage.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&bundle).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let raw_bundle = fs::read_to_string(&bundle).unwrap();
    for forbidden in [
        "sk-asr-do-not-leak-999",
        "sk-llm-super-secret-888",
        "ghp_never_export_this",
        "hunter2",
        "super-secret-jwt",
    ] {
        assert!(
            !raw_bundle.contains(forbidden),
            "backup leaked sensitive token `{forbidden}`:\n{raw_bundle}"
        );
    }
    assert!(
        raw_bundle.contains("model = \"Qwen3.8-27B\""),
        "{raw_bundle}"
    );
    assert!(
        raw_bundle.contains("https://asr.example.com/v1/audio/transcriptions"),
        "{raw_bundle}"
    );

    // Restore on Device B with --merge preserves local entries and merges userdb.
    let dev_b = dir.join("device_b");
    fs::create_dir_all(&dev_b).unwrap();
    let lex_b = dev_b.join("lexicon.tsv");
    let userdb_b = dev_b.join("userdb.tsv");
    let cfg_b_out = dev_b.join("restored-template.toml");
    fs::write(
        &lex_b,
        "# ior lexicon v1\n\
         本地词\tben'di'ci\t\t本地\t保留\t100\tenabled,pinyin,voice_asr,voice_llm\n",
    )
    .unwrap();
    fs::write(
        &userdb_b,
        "# ior userdb v1\nben'di\t本地学\t3\nzi'xue\t自学词\t2\n",
    )
    .unwrap();

    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "restore",
                bundle.to_str().unwrap(),
                "--merge",
                "--lexicon",
                lex_b.to_str().unwrap(),
                "--userdb",
                userdb_b.to_str().unwrap(),
                "--restore-config",
                cfg_b_out.to_str().unwrap(),
                "--no-reload",
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );

    let restored_lex = fs::read_to_string(&lex_b).unwrap();
    assert!(restored_lex.contains("仙盟问道"), "{restored_lex}");
    assert!(restored_lex.contains("本地词"), "{restored_lex}");
    let restored_userdb = fs::read_to_string(&userdb_b).unwrap();
    assert!(
        restored_userdb.contains("zi'xue\t自学词\t7"),
        "{restored_userdb}"
    );
    assert!(
        restored_userdb.contains("ben'di\t本地学\t3"),
        "{restored_userdb}"
    );
    let restored_cfg = fs::read_to_string(&cfg_b_out).unwrap();
    assert!(restored_cfg.contains("api_key = \"\""), "{restored_cfg}");
    assert!(!restored_cfg.contains("sk-"), "{restored_cfg}");

    let _ = fs::remove_dir_all(&dir);
}
