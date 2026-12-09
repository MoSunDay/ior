use super::*;
use crate::startup::to_engine_config;
use engine_core::config as core_config;
use engine_core::dict::Dictionary;

const MA_TSV: &str = "ma\t一\t1\nma\t二\t2\nma\t三\t3\nma\t四\t4\nma\t五\t5\nma\t六\t6\nma\t七\t7\nma\t八\t8\nma\t九\t9\nma\t十\t10\n";

fn ma_engine(raw: &str) -> IorEngine {
    let dict = Dictionary::from_tsv(MA_TSV).expect("tsv");
    let mut engine = new_engine_with(core_config::default_config(), dict);
    engine.session.raw = raw.to_string();
    refresh(&mut engine);
    engine
}

fn candidates(engine: &IorEngine) -> Vec<&str> {
    engine
        .candidates_buf
        .iter()
        .map(|c| c.to_str().expect("utf-8"))
        .collect()
}

#[test]
fn refresh_exposes_only_the_current_page() {
    let mut engine = ma_engine("ma");
    assert_eq!(candidates(&engine), ["十", "九", "八", "七", "六"]);
    assert!(page_next(&mut engine));
    assert_eq!(candidates(&engine), ["五", "四", "三", "二", "一"]);
    assert!(page_prev(&mut engine));
    assert_eq!(candidates(&engine), ["十", "九", "八", "七", "六"]);
}

#[test]
fn page_info_packs_page_and_count() {
    let mut engine = ma_engine("ma");
    assert_eq!(page_info(&engine), (1 << 16) | 2);
    page_next(&mut engine);
    assert_eq!(page_info(&engine), (2 << 16) | 2);
    let idle = new_engine();
    assert_eq!(page_info(&idle), 0);
    let mut small = ma_engine("ma");
    small.session.raw.clear();
    refresh(&mut small);
    assert_eq!(page_info(&small), 0);
}

#[test]
fn page_key_direction_follows_config() {
    let empty_dict = Dictionary::from_tsv("").expect("empty tsv");
    let engine = new_engine_with(core_config::default_config(), empty_dict.clone());
    assert_eq!(page_key_direction(&engine, 0x2D), -1);
    assert_eq!(page_key_direction(&engine, 0x3D), 1);
    assert_eq!(page_key_direction(&engine, 0xFF55), -1);
    assert_eq!(page_key_direction(&engine, 0xFF56), 1);
    assert_eq!(page_key_direction(&engine, 0x2C), 0);

    let custom = core_config::EngineConfig {
        prev_page_keys: vec!["comma".into()],
        next_page_keys: vec!["period".into()],
        ..core_config::EngineConfig::default()
    };
    let engine = new_engine_with(custom, empty_dict);
    assert_eq!(page_key_direction(&engine, 0x2C), -1);
    assert_eq!(page_key_direction(&engine, 0x2E), 1);
    assert_eq!(page_key_direction(&engine, 0x2D), 0);
}

#[test]
fn select_page_local_commits_displayed_candidate() {
    let mut engine = ma_engine("ma");
    page_next(&mut engine);
    assert!(select_page_local(&mut engine, 1));
    assert_eq!(engine.commit_buf.to_str(), Ok("四"));
    assert_eq!(engine.preedit_buf.to_str(), Ok(""));
    assert!(engine.candidates_buf.is_empty());

    let mut engine = ma_engine("ma");
    assert!(!select_page_local(&mut engine, 7));
    assert_eq!(engine.preedit_buf.to_str(), Ok("ma"));
}

#[test]
fn ascii_mode_forwards_letters_and_clears_buffers() {
    let mut engine = ma_engine("ma");
    assert_eq!(process_shift(&mut engine), 2);
    assert_eq!(engine.commit_buf.to_str(), Ok("ma"));
    assert!(ascii_mode(&engine));
    assert_eq!(engine.preedit_buf.to_str(), Ok(""));
    assert!(engine.candidates_buf.is_empty());
    assert_eq!(process_key(&mut engine, 'n'), 0);
    assert_eq!(process_key(&mut engine, 'A'), 0);
    assert_eq!(process_key(&mut engine, ','), 0);
    assert_eq!(process_shift(&mut engine), 1);
    assert!(!ascii_mode(&engine));
    assert_eq!(process_key(&mut engine, 'm'), 1);
}

#[test]
fn set_ascii_mode_is_idempotent_and_commits_pending_raw() {
    let mut engine = ma_engine("ma");
    assert!(set_ascii_mode(&mut engine, true));
    assert_eq!(engine.commit_buf.to_str(), Ok("ma"));
    assert!(take_commit(&mut engine));
    assert!(set_ascii_mode(&mut engine, true));
    assert!(!take_commit(&mut engine));
    assert!(!set_ascii_mode(&mut engine, false));
    assert!(!ascii_mode(&engine));
}

#[test]
fn committed_then_reset_keeps_pending_commit() {
    let mut engine = new_engine();
    for ch in "ni".chars() {
        assert_eq!(process_key(&mut engine, ch), 1);
    }
    assert_eq!(process_key(&mut engine, ' '), 2);
    reset(&mut engine);
    assert!(take_commit(&mut engine));
    assert!(!take_commit(&mut engine));
}

#[test]
fn buffers_track_session_state() {
    let mut engine = new_engine();
    assert_eq!(engine.preedit_buf.to_str(), Ok(""));
    assert!(engine.candidates_buf.is_empty());
    assert_eq!(process_key(&mut engine, 'n'), 1);
    assert_eq!(engine.preedit_buf.to_str(), Ok("n"));
    process_key(&mut engine, 'i');
    assert_eq!(engine.preedit_buf.to_str(), Ok("ni"));
    assert!(!engine.candidates_buf.is_empty());
}

#[test]
fn user_toml_maps_onto_engine_config() {
    let text = "[engine]\nenter_action = \"candidate\"\ndouble_pinyin = \"flypy\"\n\
                page_size = 7\nmax_candidates = 12\nchinese_punct = false\n\
                user_learning = false\n[engine.fuzzy]\nz_zh = true\nn_l = true\n";
    let loaded = user_config::apply(
        &user_config::default_table(),
        &user_config::parse(text).expect("parse"),
    )
    .expect("apply");
    let cfg = to_engine_config(&loaded);
    assert_eq!(cfg.enter_action, core_config::EnterAction::CommitBest);
    assert_eq!(cfg.double_pinyin, core_config::DoublePinyin::Xiaohe);
    assert_eq!(cfg.page_size, 7);
    assert_eq!(cfg.max_candidates, 12);
    assert!(!cfg.chinese_punct);
    assert!(!cfg.user_learning);
    assert!(cfg.fuzzy.z_zh && cfg.fuzzy.n_l);
    assert!(!cfg.fuzzy.an_ang);
}
