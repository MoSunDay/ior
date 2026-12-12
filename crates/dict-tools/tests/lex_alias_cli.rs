//! Integration tests for `dict-tools lex alias` (`05-4` voice feedback CLI).

use std::fs;
use std::path::PathBuf;

use dict_tools::cli;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ior-lex-alias-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn args(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn lex_alias_creates_appends_is_idempotent_and_validates_errors() {
    let dir = temp_dir("flow");
    let dict = dir.join("mini.tsv");
    let lex = dir.join("lexicon.tsv");
    fs::write(
        &dict,
        "xian\t仙\t500\nmeng\t盟\t400\nwen\t问\t400\ndao\t道\t400\n",
    )
    .expect("dict");
    let lex_s = lex.to_string_lossy().into_owned();
    let dict_s = dict.to_string_lossy().into_owned();

    // 1. Creates a brand-new entry with auto-annotation + alias + desc + tag.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "alias",
                "仙盟问道",
                "先蒙问道",
                "--desc",
                "全 Rust 仙侠回合制 MMO",
                "--tag",
                "项目,游戏",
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
    assert!(report.contains("added: 仙盟问道"), "{report}");
    assert!(report.contains("xian'meng'wen'dao"), "{report}");
    assert!(report.contains("先蒙问道"), "{report}");

    // 2. Appends another misheard alias to existing entry without clobbering desc.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "alias",
                "仙盟问道",
                "仙门问道",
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
    assert!(report.contains("aliased: 仙盟问道 += 仙门问道"), "{report}");

    // 3. Re-registering the same alias is cleanly idempotent.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "alias",
                "仙盟问道",
                "仙门问道",
                "--lexicon",
                &lex_s,
                "--no-reload",
            ]),
            &mut out,
        ),
        cli::EXIT_OK
    );
    assert!(String::from_utf8(out).unwrap().contains("unchanged:"));

    let saved = fs::read_to_string(&lex).expect("read lexicon");
    assert!(saved.contains("仙门问道|先蒙问道"), "{saved}");
    assert!(saved.contains("全 Rust 仙侠回合制 MMO"), "{saved}");
    assert!(saved.contains("voice_asr,voice_llm"), "{saved}");

    // 4. Usage error on missing positional arg; format error on self-alias.
    let mut out = Vec::new();
    assert_eq!(
        cli::run(&args(&["lex", "alias", "only_one"]), &mut out),
        cli::EXIT_USAGE
    );
    let mut out = Vec::new();
    assert_eq!(
        cli::run(
            &args(&[
                "lex",
                "alias",
                "仙盟问道",
                "仙盟问道",
                "--lexicon",
                &lex_s,
                "--no-reload",
            ]),
            &mut out,
        ),
        cli::EXIT_FORMAT
    );

    let _ = fs::remove_dir_all(&dir);
}
