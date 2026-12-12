use super::*;
use crate::lexicon::{get, lookup_pinyin, new, new_entry, upsert};

#[test]
fn roundtrip_is_byte_deterministic_and_preserves_all_fields() {
    let mut lex = new();
    let mut a = new_entry("仙盟问道", vec!["xian'meng'wen'dao".into()]);
    a.aliases = vec!["先蒙问道".into(), "先盟|问道".into()];
    a.tags = vec!["项目".into(), "游戏".into()];
    a.description = "全 Rust 仙侠 MMO | 路径 C:\\ior".into();
    a.priority = 250;
    a.pinned = true;
    a.always_llm = true;
    upsert(&mut lex, a).unwrap();

    let mut b = new_entry(
        "Opencoder",
        vec!["opencoder".into(), "ou'peng'kou'de".into()],
    );
    b.aliases = vec!["欧鹏扣德".into()];
    b.enabled = false;
    b.scope = LexiconScope {
        pinyin: true,
        voice_asr: false,
        voice_llm: true,
    };
    upsert(&mut lex, b).unwrap();

    let bytes = to_tsv(&lex);
    let parsed = from_tsv(&bytes).expect("roundtrip parses");
    assert_eq!(parsed, lex);
    assert_eq!(to_tsv(&parsed), bytes);

    let got_a = get(&parsed, "仙盟问道").unwrap();
    assert_eq!(got_a.aliases, vec!["先盟|问道", "先蒙问道"]);
    assert_eq!(got_a.description, "全 Rust 仙侠 MMO | 路径 C:\\ior");
    assert!(got_a.pinned && got_a.always_llm && got_a.enabled);

    let got_b = get(&parsed, "Opencoder").unwrap();
    assert!(!got_b.enabled);
    assert!(got_b.scope.pinyin && !got_b.scope.voice_asr && got_b.scope.voice_llm);
}

#[test]
fn accepts_hand_edited_shorthand_bom_and_crlf() {
    let raw = "\u{feff}# ior lexicon v1\r\n\
               # custom comment\r\n\
               \r\n\
               千问模型\tqian wen mo xing\r\n\
               Opencoder\topencoder\t欧鹏扣德\tAI\t舰队控制台\r\n";
    let lex = from_tsv(raw.as_bytes()).expect("shorthand parses");
    let q = get(&lex, "千问模型").unwrap();
    assert_eq!(q.pinyins, vec!["qian'wen'mo'xing"]);
    assert_eq!(q.priority, DEFAULT_PRIORITY);
    assert!(q.enabled && q.scope.pinyin && q.scope.voice_asr && q.scope.voice_llm);
    assert_eq!(
        lookup_pinyin(&lex, "qian'wen'mo'xing"),
        vec![("千问模型".to_string(), DEFAULT_PRIORITY, false)]
    );

    let op = get(&lex, "Opencoder").unwrap();
    assert_eq!(op.aliases, vec!["欧鹏扣德"]);
    assert_eq!(op.tags, vec!["AI"]);
    assert_eq!(op.description, "舰队控制台");
}

#[test]
fn rejects_corrupt_header_flags_columns_and_escapes_with_line_numbers() {
    let bad_hdr = from_tsv(b"# ior lexicon v9\nfoo\tfoo\n").unwrap_err();
    assert!(bad_hdr.starts_with("line 1: unsupported lexicon header"));

    let bad_cols = from_tsv(b"# ior lexicon v1\nonly_one_col\n").unwrap_err();
    assert!(bad_cols.starts_with("line 2: expected 2..=7"));

    let bad_prio = from_tsv(b"foo\tfoo\t\t\t\tabc\tenabled\n").unwrap_err();
    assert!(bad_prio.starts_with("line 1: invalid priority"));

    let bad_flag = from_tsv(b"foo\tfoo\t\t\t\t100\tenabled,pined\n").unwrap_err();
    assert!(bad_flag.starts_with("line 1: unknown flag `pined`"));

    let bad_esc = from_tsv(b"foo\tfoo\tbar\\x\n").unwrap_err();
    assert!(bad_esc.starts_with("line 1: invalid escape"));

    assert!(from_tsv(b"\xff\xfe").is_err());
}

#[test]
fn none_flags_disables_all_channels_cleanly() {
    let raw = b"# ior lexicon v1\nfoo\tfoo\t\t\t\t10\tnone\n";
    let lex = from_tsv(raw).unwrap();
    let e = get(&lex, "foo").unwrap();
    assert!(!e.enabled && !e.pinned && !e.always_llm);
    assert!(!e.scope.pinyin && !e.scope.voice_asr && !e.scope.voice_llm);
    let back = String::from_utf8(to_tsv(&lex)).unwrap();
    assert!(back.contains("\t10\tnone\n"));
}
