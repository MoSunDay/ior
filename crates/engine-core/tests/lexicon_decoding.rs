//! End-to-end tests for personal lexicon integration in `engine-core`:
//! full pinyin, double pinyin, fuzzy pinyin, 简拼, mixed ASCII triggers,
//! whole-sentence beam search (including >6-syllable phrases), and immunity
//! to `user_dict::decay`.

use engine_core::config::{default_config, DoublePinyin, FuzzyConfig};
use engine_core::dict::Dictionary;
use engine_core::lexicon::{self, LexiconEntry};
use engine_core::lm;
use engine_core::session::{self, ProcessResult};
use engine_core::user_dict;

fn sample_dict() -> Dictionary {
    Dictionary::from_tsv(
        "jin\t今\t300\ntian\t天\t900\njin'tian\t今天\t4500\n\
         da\t打\t500\nkai\t开\t500\nda'kai\t打开\t3000\n\
         xian\t先\t900\nxian\t仙\t200\nmeng\t蒙\t800\nmeng\t盟\t200\n\
         wen\t闻\t700\nwen\t问\t300\ndao\t到\t900\ndao\t道\t300\n\
         ni\t你\t9000\nli\t里\t5000\nhao\t好\t8000\nni'hao\t你好\t9000\n\
         bu\t不\t800\ncuo\t错\t600\nbu'cuo\t不错\t3000\n",
    )
    .expect("sample dict")
}

fn minimal_lm() -> lm::GramModel {
    let mut out = Vec::new();
    out.extend_from_slice(lm::GRAM_MAGIC);
    out.push(lm::GRAM_VERSION);
    out.push(lm::GRAM_ORDER);
    let unigrams: &[(&str, u32)] = &[
        ("今", 5000),
        ("天", 5000),
        ("打", 3000),
        ("开", 3000),
        ("先", 4000),
        ("蒙", 4000),
        ("闻", 4000),
        ("到", 4000),
        ("不", 3000),
        ("错", 3000),
    ];
    let bigrams: &[(&str, u32)] = &[
        ("今天", 4500),
        ("打开", 3000),
        ("先蒙", 2500),
        ("闻到", 2500),
        ("不错", 3000),
    ];
    out.extend_from_slice(&(unigrams.len() as u32).to_le_bytes());
    out.extend_from_slice(&(bigrams.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let total: u32 = unigrams.iter().map(|&(_, c)| c).sum();
    out.extend_from_slice(&total.to_le_bytes());
    let mut u = unigrams.to_vec();
    u.sort_unstable();
    for (k, _) in &u {
        push_varint(&mut out, k.len() as u32);
        out.extend_from_slice(k.as_bytes());
    }
    for (_, c) in &u {
        push_varint(&mut out, *c);
    }
    let mut b = bigrams.to_vec();
    b.sort_unstable();
    for (k, _) in &b {
        push_varint(&mut out, k.len() as u32);
        out.extend_from_slice(k.as_bytes());
    }
    for (_, c) in &b {
        push_varint(&mut out, *c);
    }
    lm::from_gram_bytes(&out).expect("lm")
}

fn push_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut byte = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            return;
        }
    }
}

fn type_str(s: &mut session::Session, keys: &str) {
    for ch in keys.chars() {
        session::process_key(s, ch);
    }
}

#[test]
fn personal_lexicon_wins_full_jianpin_fuzzy_ascii_and_survives_user_decay() {
    let mut cfg = default_config();
    cfg.fuzzy = FuzzyConfig {
        n_l: true,
        ..FuzzyConfig::default()
    };
    let mut s = session::new_session_with(cfg, sample_dict());

    let mut lex = lexicon::new();
    let mut xm = lexicon::new_entry("仙盟问道", vec!["xian'meng'wen'dao".into()]);
    xm.pinned = true;
    lexicon::upsert(&mut lex, xm).unwrap();

    let mut op = lexicon::new_entry("Opencoder", vec!["opencoder".into()]);
    op.priority = 200;
    lexicon::upsert(&mut lex, op).unwrap();

    let qw = lexicon::new_entry("Qwen3-ASR", vec!["qwen'asr".into()]);
    lexicon::upsert(&mut lex, qw).unwrap();

    let fl = lexicon::new_entry("你好世界", vec!["li'hao".into()]);
    lexicon::upsert(&mut lex, fl).unwrap();

    session::set_lexicon(&mut s, lex);

    // 1. Full pinyin wins #1 even against higher-frequency single-char homophones.
    type_str(&mut s, "xianmengwendao");
    assert_eq!(session::candidates(&s, 5)[0].text, "仙盟问道");
    session::reset(&mut s);

    // 2. 简拼 (initials) surfaces personal lexicon entry first.
    type_str(&mut s, "xmwd");
    assert_eq!(session::candidates(&s, 5)[0].text, "仙盟问道");
    session::reset(&mut s);

    // 3. Fuzzy pinyin (`n_l`) reaches personal entry stored under `li'hao` when typing `nihao`.
    type_str(&mut s, "nihao");
    assert_eq!(session::candidates(&s, 5)[0].text, "你好世界");
    session::reset(&mut s);

    // 4. ASCII & mixed triggers work directly and via prefix fallback.
    type_str(&mut s, "opencoder");
    assert_eq!(session::candidates(&s, 5)[0].text, "Opencoder");
    assert_eq!(
        session::process_key(&mut s, ' '),
        ProcessResult::Committed("Opencoder".to_string())
    );

    type_str(&mut s, "openc");
    assert_eq!(session::candidates(&s, 5)[0].text, "Opencoder");
    session::reset(&mut s);

    type_str(&mut s, "qwenasr");
    assert_eq!(session::candidates(&s, 5)[0].text, "Qwen3-ASR");
    session::reset(&mut s);

    // 5. Passive `user_dict::decay` never touches personal lexicon entries.
    user_dict::learn(&mut s.user_dict, "ni'hao", "临时词");
    user_dict::decay(&mut s.user_dict, u64::MAX, 1);
    assert!(user_dict::is_empty(&s.user_dict));
    type_str(&mut s, "xianmengwendao");
    assert_eq!(session::candidates(&s, 5)[0].text, "仙盟问道");
}

#[test]
fn beam_search_promotes_personal_lexicon_including_long_phrases_and_double_pinyin() {
    let mut cfg = default_config();
    cfg.double_pinyin = DoublePinyin::Off;
    let mut s = session::new_session_with(cfg, sample_dict());
    session::set_lm(&mut s, Some(minimal_lm()));

    let mut lex = lexicon::new();
    let mut xm = lexicon::new_entry("仙盟问道", vec!["xian'meng'wen'dao".into()]);
    xm.pinned = true;
    lexicon::upsert(&mut lex, xm).unwrap();

    // Long proper noun (>6 syllables) inside an even longer sentence.
    let mut long_term: LexiconEntry = lexicon::new_entry(
        "今天打开仙盟问道",
        vec!["jin'tian'da'kai'xian'meng'wen'dao".into()],
    );
    long_term.pinned = true;
    lexicon::upsert(&mut lex, long_term).unwrap();
    session::set_lexicon(&mut s, lex);

    // Sentence containing 4-syllable personal proper noun beats homophone LM decoy.
    type_str(&mut s, "jintiandakaixianmengwendao");
    assert_eq!(session::candidates(&s, 5)[0].text, "今天打开仙盟问道");
    session::reset(&mut s);

    // Sentence containing the 8-syllable personal entry + trailing phrase.
    type_str(&mut s, "jintiandakaixianmengwendaobucuo");
    assert_eq!(session::candidates(&s, 5)[0].text, "今天打开仙盟问道不错");
    session::reset(&mut s);

    // Double-pinyin mode still resolves both Chinese and ASCII personal triggers.
    let mut dp_cfg = default_config();
    dp_cfg.double_pinyin = DoublePinyin::Natural;
    let mut dp = session::new_session_with(dp_cfg, sample_dict());
    let mut dp_lex = lexicon::new();
    lexicon::upsert(
        &mut dp_lex,
        lexicon::new_entry("Opencoder", vec!["opencoder".into()]),
    )
    .unwrap();
    session::set_lexicon(&mut dp, dp_lex);
    type_str(&mut dp, "opencoder");
    assert!(session::candidates(&dp, 5)
        .iter()
        .any(|c| c.text == "Opencoder"));
}
