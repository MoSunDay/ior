//! Whole-sentence auto-word formation & high-frequency unlogged word promotion
//! recommendations (`03-3`, M3 completion).
//!
//! Covers:
//! - multi-step span selection auto-forming a clean 2–8 char CJK phrase and
//!   surfacing it on repeat typing;
//! - noise suppression: backspace rework (`staged_dirty`), oversized (> 8 char)
//!   one-off sentences, non-CJK tokens, already-top-1 static dictionary entries,
//!   and `auto_learn_sentence = false`;
//! - `user_dict::recommend_promotions` filtering by `min_freq`, excluding static
//!   dict and personal lexicon entries, and deterministic frequency ordering.

use engine_core::config::{default_config, EngineConfig};
use engine_core::dict::Dictionary;
use engine_core::lexicon;
use engine_core::session::{
    self, new_session_with, process_key, select_flat, ProcessResult, Session,
};
use engine_core::user_dict::{self, PromotionCandidate};

const TEST_DICT: &str = "\
xian\t仙\t500\n\
meng\t盟\t400\n\
wen\t问\t450\n\
dao\t道\t450\n\
xian'meng\t仙盟\t10\n\
ni\t你\t900\n\
hao\t好\t900\n\
ni'hao\t你好\t9000\n\
yi\t一\t500\n\
er\t二\t500\n\
san\t三\t500\n\
si\t四\t500\n\
wu\t五\t500\n\
liu\t六\t500\n\
qi\t七\t500\n\
ba\t八\t500\n\
jiu\t九\t500\n";

fn make_session(auto_learn_sentence: bool) -> Session {
    let cfg = EngineConfig {
        auto_learn_sentence,
        ..default_config()
    };
    new_session_with(cfg, Dictionary::from_tsv(TEST_DICT).expect("dict"))
}

fn type_str(s: &mut Session, keys: &str) {
    for ch in keys.chars() {
        assert_eq!(process_key(s, ch), ProcessResult::Editing);
    }
}

fn pick(s: &mut Session, text: &str) -> ProcessResult {
    let idx = session::candidates(s, 50)
        .iter()
        .position(|c| c.text == text)
        .unwrap_or_else(|| panic!("expected candidate '{text}'"));
    select_flat(s, idx)
}

#[test]
fn multi_step_span_selection_auto_forms_phrase_and_floats_on_repeat() {
    let mut s = make_session(true);
    // Compose "仙盟问道" in two steps: stage "仙盟", then commit "问道" via "问" + "道".
    for _ in 0..3 {
        type_str(&mut s, "xianmengwendao");
        assert_eq!(pick(&mut s, "仙盟"), ProcessResult::Editing);
        assert_eq!(pick(&mut s, "问"), ProcessResult::Editing);
        assert_eq!(
            pick(&mut s, "道"),
            ProcessResult::Committed("仙盟问道".into())
        );
    }
    let learned = user_dict::lookup(&s.user_dict, "xian'meng'wen'dao");
    assert_eq!(learned, vec![("仙盟问道".to_string(), 3)]);

    // On repeat input, the newly formed word rises straight to rank #1!
    type_str(&mut s, "xianmengwendao");
    let cands = session::candidates(&s, 10);
    assert_eq!(
        cands[0].text, "仙盟问道",
        "formed phrase must lead candidates"
    );
}

#[test]
fn mid_composition_backspace_noise_suppresses_composed_auto_learning() {
    let mut s = make_session(true);
    type_str(&mut s, "xianmengwendao");
    assert_eq!(pick(&mut s, "仙盟"), ProcessResult::Editing);
    // Simulate typing mistake and backspacing while a span is staged.
    assert_eq!(process_key(&mut s, '\u{8}'), ProcessResult::Editing);
    assert_eq!(process_key(&mut s, 'o'), ProcessResult::Editing);
    assert!(s.staged_dirty);
    assert_eq!(pick(&mut s, "问"), ProcessResult::Editing);
    assert_eq!(
        pick(&mut s, "道"),
        ProcessResult::Committed("仙盟问道".into())
    );
    assert!(!s.staged_dirty, "dirty flag resets on commit");

    // Noisy composition must NOT pollute user_dict under the full key.
    assert!(
        user_dict::lookup(&s.user_dict, "xian'meng'wen'dao").is_empty(),
        "mid-composition backspace must suppress composed auto-word formation"
    );
}

#[test]
fn oversized_sentences_and_static_top1_and_disabled_flag_are_filtered() {
    // 1. 9-character (> AUTO_WORD_MAX_CHARS=8) composed sentence must NOT be stored as a word.
    let mut s = make_session(true);
    type_str(&mut s, "yiersansiwuliuqibajiu");
    for ch in ["一", "二", "三", "四", "五", "六", "七", "八"] {
        assert_eq!(pick(&mut s, ch), ProcessResult::Editing);
    }
    assert_eq!(
        pick(&mut s, "九"),
        ProcessResult::Committed("一二三四五六七八九".into())
    );
    assert!(
        user_dict::lookup(&s.user_dict, "yi'er'san'si'wu'liu'qi'ba'jiu").is_empty(),
        "9-char sentence must not pollute user_dict"
    );

    // 2. Composing "你"+"好" when "你好" is ALREADY static rank #1 for `ni'hao` is skipped.
    type_str(&mut s, "nihao");
    assert_eq!(pick(&mut s, "你"), ProcessResult::Editing);
    assert_eq!(pick(&mut s, "好"), ProcessResult::Committed("你好".into()));
    assert!(
        user_dict::lookup(&s.user_dict, "ni'hao").is_empty(),
        "already-top-1 static dict entry should not duplicate into user_dict"
    );

    // 3. Respects `auto_learn_sentence = false`.
    let mut off = make_session(false);
    type_str(&mut off, "xianmengwendao");
    assert_eq!(pick(&mut off, "仙盟"), ProcessResult::Editing);
    assert_eq!(pick(&mut off, "问"), ProcessResult::Editing);
    assert_eq!(
        pick(&mut off, "道"),
        ProcessResult::Committed("仙盟问道".into())
    );
    assert!(user_dict::lookup(&off.user_dict, "xian'meng'wen'dao").is_empty());
}

#[test]
fn recommend_promotions_filters_threshold_static_dict_and_personal_lexicon() {
    let dict = Dictionary::from_tsv(TEST_DICT).expect("dict");
    let mut u = user_dict::new();
    let mut lex = lexicon::new();

    // Unlogged high-freq phrases (should be recommended, sorted by freq desc).
    for _ in 0..5 {
        user_dict::learn(&mut u, "xian'meng'wen'dao", "仙盟问道");
    }
    for _ in 0..3 {
        user_dict::learn(&mut u, "wen'dao'ji", "问道记");
    }
    // Below threshold (freq=2 < 3) -> excluded.
    for _ in 0..2 {
        user_dict::learn(&mut u, "di'pin", "低频");
    }
    // Single char (len=1) -> excluded.
    for _ in 0..10 {
        user_dict::learn(&mut u, "xian", "仙");
    }
    // Already in static dict ("你好" under ni'hao) -> excluded.
    for _ in 0..10 {
        user_dict::learn(&mut u, "ni'hao", "你好");
    }
    // Already promoted into personal lexicon -> excluded.
    for _ in 0..8 {
        user_dict::learn(&mut u, "yi'shou'lu", "已收录");
    }
    lexicon::upsert(
        &mut lex,
        lexicon::new_entry("已收录", vec!["yi'shou'lu".into()]),
    )
    .unwrap();

    let recs = user_dict::recommend_promotions(&u, &dict, &lex, 0);
    assert_eq!(
        recs,
        vec![
            PromotionCandidate {
                pinyin: "xian'meng'wen'dao".into(),
                term: "仙盟问道".into(),
                freq: 5,
            },
            PromotionCandidate {
                pinyin: "wen'dao'ji".into(),
                term: "问道记".into(),
                freq: 3,
            },
        ]
    );

    // Once promoted to personal lexicon, it disappears from recommendations.
    lexicon::upsert(
        &mut lex,
        lexicon::new_entry("仙盟问道", vec!["xian'meng'wen'dao".into()]),
    )
    .unwrap();
    let after = user_dict::recommend_promotions(&u, &dict, &lex, 3);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].term, "问道记");
}
