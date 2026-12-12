//! Integration tests for `dict-tools lex` (`ior-lex` CLI): covers every
//! subcommand (`add`, `edit`, `rm`, `enable`, `disable`, `list`, `search`,
//! `show`, `stats`, `import`, `export`), offline auto-annotation, `--from-stdin`
//! batching, deduplication/updates, and exit codes.

use std::fs;
use std::path::PathBuf;

use dict_tools::cli;
use dict_tools::lex_cmd;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ior-lex-cli-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn lex_full_crud_auto_annotate_inspect_rename_and_export_roundtrip() {
    let dir = temp_dir("crud");
    let dict = dir.join("mini.tsv");
    let lex = dir.join("lexicon.tsv");
    let exported = dir.join("exported.tsv");
    let imported_lex = dir.join("lexicon-imported.tsv");

    fs::write(
        &dict,
        "zhong\t重\t500\nchong\t重\t400\nqing\t庆\t400\nchong'qing\t重庆\t900\n\
         da\t大\t500\nmo\t模\t400\nxing\t型\t400\n",
    )
    .expect("write dict");

    let lex_s = lex.to_string_lossy().into_owned();
    let dict_s = dict.to_string_lossy().into_owned();
    let exp_s = exported.to_string_lossy().into_owned();
    let imp_s = imported_lex.to_string_lossy().into_owned();

    // 1. `lex add` without --pinyin auto-annotates & echoes polyphonic alternatives.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "add",
                "重庆",
                "--tag",
                "地名",
                "--pin",
                "--lexicon",
                &lex_s,
                "--dict",
                &dict_s,
                "--no-reload",
            ]),
            &mut out,
        ),
        cli::EXIT_OK
    );
    let report = String::from_utf8(out).unwrap();
    assert!(report.contains("added: 重庆  [chong'qing]"), "{report}");
    assert!(report.contains("[PIN]"), "{report}");

    // 2. Adding the same term again updates cleanly without duplication.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "add",
                "Opencoder",
                "--alias",
                "欧朋扣德,欧盆",
                "--desc",
                "AI coding platform",
                "--tag",
                "AI,work",
                "--priority",
                "250",
                "--always-llm",
                "--lexicon",
                &lex_s,
                "--dict",
                &dict_s,
                "--no-reload",
            ]),
            &mut out,
        ),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out).unwrap().contains("added: Opencoder"));

    // 3. `lex list`, `lex search`, `lex show`, `lex stats` make entries inspectable.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "list", "--tag", "AI", "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let listed = String::from_utf8(out).unwrap();
    assert!(listed.contains("Opencoder"), "{listed}");
    assert!(!listed.contains("重庆"), "{listed}");

    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "search", "欧朋", "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out).unwrap().contains("Opencoder"));

    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "show", "Opencoder", "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let shown = String::from_utf8(out).unwrap();
    assert!(shown.contains("AI coding platform"), "{shown}");
    assert!(shown.contains("always_llm:  true"), "{shown}");

    let mut out = Vec::new();
    assert_eq!(
        cli::run(&args(&["lex", "stats", "--lexicon", &lex_s]), &mut out),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out)
        .unwrap()
        .contains("total=2 enabled=2 pinned=1"));

    // 4. `lex edit` edits in place including --rename, --add-alias, --rm-alias.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "edit",
                "Opencoder",
                "--rename",
                "OpencoderFleet",
                "--add-alias",
                "舰队控制台",
                "--rm-alias",
                "欧盆",
                "--priority",
                "400",
                "--lexicon",
                &lex_s,
                "--no-reload",
            ]),
            &mut out,
        ),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out)
        .unwrap()
        .contains("edited: Opencoder -> OpencoderFleet"));

    // Old term must be gone; new term must carry updated alias & priority.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "show", "Opencoder", "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_FORMAT
    );
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "show", "OpencoderFleet", "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let shown = String::from_utf8(out).unwrap();
    assert!(shown.contains("舰队控制台"), "{shown}");
    assert!(!shown.contains("欧盆"), "{shown}");
    assert!(shown.contains("priority:    400"), "{shown}");

    // 5. `lex disable` / `lex enable` toggle cleanly without deleting.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "disable",
                "OpencoderFleet",
                "--lexicon",
                &lex_s,
                "--no-reload"
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let mut out = Vec::new();
    assert_eq!(
        cli::run(&args(&["lex", "list", "--lexicon", &lex_s]), &mut out),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out)
        .unwrap()
        .contains("[OFF] OpencoderFleet"));

    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "enable",
                "OpencoderFleet",
                "--lexicon",
                &lex_s,
                "--no-reload"
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );

    // 6. `lex export` -> `lex import` round-trips cleanly.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "export", &exp_s, "--lexicon", &lex_s]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&["lex", "import", &exp_s, "--lexicon", &imp_s, "--no-reload"]),
            &mut out
        ),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out).unwrap().contains("2 added"));

    // 7. `lex rm` deletes an entry and returns exit 3 on missing entry.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "rm",
                "OpencoderFleet",
                "--lexicon",
                &lex_s,
                "--no-reload"
            ]),
            &mut out
        ),
        cli::EXIT_OK
    );
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "rm",
                "OpencoderFleet",
                "--lexicon",
                &lex_s,
                "--no-reload"
            ]),
            &mut out
        ),
        cli::EXIT_FORMAT
    );

    // 8. Usage error -> exit 1.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(&args(&["lex", "bogus"]), &mut out),
        cli::EXIT_USAGE
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lex_add_from_stdin_batches_and_auto_annotates() {
    let dir = temp_dir("stdin");
    let dict = dir.join("mini.tsv");
    let lex = dir.join("lexicon.tsv");
    fs::write(&dict, "da\t大\t500\nmo\t模\t400\nxing\t型\t400\n").expect("dict");

    let opts = lex_cmd::parse_lex(&args(&[
        "add",
        "--from-stdin",
        "--tag",
        "batch,AI",
        "--pin",
        "--lexicon",
        lex.to_str().unwrap(),
        "--dict",
        dict.to_str().unwrap(),
        "--no-reload",
    ]))
    .expect("parse");

    let mut out = Vec::new();
    lex_cmd::run_lex(&opts, Some("- 大模型\n- Qwen3\n"), &mut out).expect("run_lex");
    let report = String::from_utf8(out).unwrap();
    assert!(report.contains("2 added"), "{report}");

    let saved = fs::read_to_string(&lex).expect("read lexicon");
    assert!(saved.contains("大模型\tda'mo'xing"), "{saved}");
    assert!(saved.contains("Qwen3\tqwen"), "{saved}");
    assert!(saved.contains("pinned"), "{saved}");
    assert!(saved.contains("AI|batch"), "{saved}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lex_recommend_lists_and_promotes_high_freq_userdb_words() {
    let dir = temp_dir("recommend");
    let dict = dir.join("mini.tsv");
    let lex = dir.join("lexicon.tsv");
    fs::write(&dict, "ni'hao\t你好\t900\n").expect("dict");
    fs::write(
        dir.join("userdb.tsv"),
        "# ior userdb v1\nxian'meng'wen'dao\t仙盟问道\t5\n\
         ni'hao\t你好\t9\nou'er\t偶尔\t1\n",
    )
    .expect("userdb");

    let (lex_s, dict_s) = (
        lex.to_string_lossy().into_owned(),
        dict.to_string_lossy().into_owned(),
    );
    let run_rec = |extra: &[&str]| -> String {
        let mut argv = vec![
            "lex",
            "recommend",
            "--lexicon",
            &lex_s,
            "--dict",
            &dict_s,
            "--no-reload",
        ];
        argv.extend_from_slice(extra);
        let mut out = Vec::new();
        assert_eq!(cli::run(&args(&argv), &mut out), cli::EXIT_OK);
        String::from_utf8(out).unwrap()
    };

    let listed = run_rec(&["--min-freq", "3"]);
    assert!(
        listed.contains("仙盟问道") && !listed.contains("你好") && !listed.contains("偶尔"),
        "{listed}"
    );
    assert!(run_rec(&["--promote"]).contains("promoted 1 word(s)"));
    assert!(fs::read_to_string(&lex)
        .unwrap()
        .contains("仙盟问道\txian'meng'wen'dao"));
    assert!(run_rec(&[]).contains("no high-frequency unlogged words"));
    let _ = fs::remove_dir_all(&dir);
}
