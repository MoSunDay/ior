//! Integration & performance tests for `engine_core::lexicon_rag` (`05-1`).

use std::time::Instant;

use engine_core::annotator::build_annotator;
use engine_core::config::FuzzyConfig;
use engine_core::dict::Dictionary;
use engine_core::lexicon::{self, LexiconEntry, LexiconScope};
use engine_core::lexicon_rag::{
    build_rag_index, build_rag_index_from_entries, estimate_rendered_chars,
    retrieve_relevant_entries, RagBudget, RetrievalReason,
};

fn sample_dict() -> Dictionary {
    let tsv = "\
xian\t仙\t500\nxian\t先\t600\nmeng\t盟\t400\nmen\t门\t700\nwen\t问\t800\nwan\t万\t600\ndao\t道\t850\n\
ou\t欧\t500\npeng\t鹏\t400\npeng\t朋\t600\nkou\t扣\t350\nde\t德\t500\nde\t得\t800\n\
zhang\t张\t700\nming\t明\t750\nmin\t民\t700\nyuan\t远\t600\nyuan\t园\t500\n\
xing\t星\t700\nchen\t辰\t500\nda\t大\t950\nhai\t海\t800\n\
jin\t今\t850\ntian\t天\t900\nqi\t气\t800\nhen\t很\t900\nhao\t好\t950\n\
wo\t我\t990\nyong\t用\t800\nkan\t看\t900\nren\t任\t700\nwu\t务\t700\n\
ce\t测\t700\nshi\t试\t750\nyu\t语\t700\nyin\t音\t700\n";
    Dictionary::from_tsv(tsv).expect("dict")
}

fn entry(
    term: &str,
    pinyins: &[&str],
    aliases: &[&str],
    desc: &str,
    priority: u32,
    always_llm: bool,
) -> LexiconEntry {
    LexiconEntry {
        term: term.to_string(),
        pinyins: pinyins.iter().map(|s| (*s).to_string()).collect(),
        aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
        tags: Vec::new(),
        description: desc.to_string(),
        priority,
        pinned: false,
        always_llm,
        scope: LexiconScope {
            pinyin: true,
            voice_asr: true,
            voice_llm: true,
        },
        enabled: true,
    }
}

#[test]
fn retrieves_literal_alias_mixed_phonetic_near_and_always_context() {
    let dict = sample_dict();
    let ann = build_annotator(&dict);
    let mut lex = lexicon::new();
    for item in [
        entry(
            "仙盟问道",
            &["xian'meng'wen'dao"],
            &["先蒙问道"],
            "修仙项目名",
            200,
            false,
        ),
        entry(
            "Opencoder",
            &["opencoder"],
            &["欧鹏扣德"],
            "AI 编程平台",
            220,
            false,
        ),
        entry(
            "Qwen3-ASR",
            &["qwen'asr"],
            &["千问语音"],
            "远端语音识别模型",
            180,
            false,
        ),
        entry(
            "张明远",
            &["zhang'ming'yuan"],
            &[],
            "后端架构师",
            150,
            false,
        ),
        entry(
            "星辰大海",
            &["xing'chen'da'hai"],
            &[],
            "长期规划代号",
            160,
            true,
        ),
    ] {
        lexicon::upsert(&mut lex, item).expect("upsert");
    }
    let idx = build_rag_index(&lex, &ann, FuzzyConfig::default());

    // 1. Literal term + alias + mixed-token + phonetic near (edit distance 1: 仙盟万道 -> 仙盟问道)
    let hits = retrieve_relevant_entries(
        "今天用欧朋扣得在仙盟万道里测试 qwen 模型，并通知张民园。",
        &idx,
        &ann,
        RagBudget::default(),
    );
    let terms: Vec<&str> = hits.iter().map(|r| r.entry.term.as_str()).collect();
    assert!(
        terms.contains(&"Opencoder"),
        "phonetic alias drift: {hits:?}"
    );
    assert!(
        terms.contains(&"仙盟问道"),
        "edit-dist-1 phonetic near: {hits:?}"
    );
    assert!(terms.contains(&"Qwen3-ASR"), "mixed ASCII token: {hits:?}");
    assert!(terms.contains(&"张明远"), "fuzzy phonetic match: {hits:?}");
    assert!(terms.contains(&"星辰大海"), "always_llm fallback: {hits:?}");

    // 2. Verify exact reasons & ranking: literal term beats always_llm fallback.
    let lit_hits = retrieve_relevant_entries("打开 Opencoder", &idx, &ann, RagBudget::default());
    assert_eq!(lit_hits[0].entry.term, "Opencoder");
    assert_eq!(lit_hits[0].reason, RetrievalReason::LiteralTerm);
    assert_eq!(lit_hits[1].entry.term, "星辰大海");
    assert_eq!(lit_hits[1].reason, RetrievalReason::AlwaysContext);
}

#[test]
fn zero_matches_without_always_llm_returns_empty_for_zero_prompt_bloat() {
    let dict = sample_dict();
    let ann = build_annotator(&dict);
    let entries = vec![
        entry(
            "仙盟问道",
            &["xian'meng'wen'dao"],
            &["先蒙问道"],
            "项目名",
            200,
            false,
        ),
        entry(
            "Opencoder",
            &["opencoder"],
            &["欧鹏扣德"],
            "编程平台",
            200,
            false,
        ),
    ];
    let idx = build_rag_index_from_entries(&entries, &ann, FuzzyConfig::default());

    let hits = retrieve_relevant_entries("今天天气很好", &idx, &ann, RagBudget::default());
    assert!(
        hits.is_empty(),
        "unrelated transcript must yield empty RAG list: {hits:?}"
    );
}

#[test]
fn enforces_max_entries_max_chars_and_always_cap_deterministically() {
    let dict = sample_dict();
    let ann = build_annotator(&dict);
    let mut entries = Vec::new();
    for i in 0..12 {
        entries.push(entry(
            &format!("CoreTerm{i:02}"),
            &["core"],
            &[],
            "这是一个用来验证字符预算截断的较长描述文本",
            100 + i,
            true,
        ));
    }
    let idx = build_rag_index_from_entries(&entries, &ann, FuzzyConfig::default());

    // Cap always_llm at 3 entries.
    let by_always = retrieve_relevant_entries(
        "今天天气很好",
        &idx,
        &ann,
        RagBudget {
            max_entries: 24,
            max_chars: 1_200,
            max_always_entries: 3,
        },
    );
    assert_eq!(by_always.len(), 3);
    assert_eq!(by_always[0].entry.term, "CoreTerm11");
    assert_eq!(by_always[1].entry.term, "CoreTerm10");
    assert_eq!(by_always[2].entry.term, "CoreTerm09");

    // Cap total rendered characters tightly so only 2 entries fit.
    let single_cost = estimate_rendered_chars(&entries[0]);
    let by_chars = retrieve_relevant_entries(
        "今天天气很好",
        &idx,
        &ann,
        RagBudget {
            max_entries: 10,
            max_chars: single_cost * 2 + 2,
            max_always_entries: 8,
        },
    );
    assert_eq!(by_chars.len(), 2);
}

#[test]
fn thousand_entry_lexicon_retrieval_completes_under_two_milliseconds() {
    let dict = sample_dict();
    let ann = build_annotator(&dict);
    let syl_pool = [
        "xian", "meng", "wen", "dao", "ou", "peng", "kou", "de", "zhang", "ming", "yuan", "xing",
        "chen", "da", "hai", "jin", "tian", "qi", "ren", "wu", "yu", "yin",
    ];
    let mut entries = Vec::with_capacity(1_000);
    entries.push(entry(
        "仙盟问道",
        &["xian'meng'wen'dao"],
        &["先蒙问道"],
        "修仙项目",
        250,
        false,
    ));
    entries.push(entry(
        "Opencoder",
        &["opencoder"],
        &["欧鹏扣德"],
        "AI 平台",
        250,
        false,
    ));
    for i in 0..998usize {
        let s1 = syl_pool[i % syl_pool.len()];
        let s2 = syl_pool[(i * 7 + 3) % syl_pool.len()];
        let s3 = syl_pool[(i * 13 + 5) % syl_pool.len()];
        entries.push(entry(
            &format!("词条{i:04}"),
            &[&format!("{s1}'{s2}'{s3}")],
            &[],
            "合成压测词条",
            100,
            false,
        ));
    }
    let idx = build_rag_index_from_entries(&entries, &ann, FuzzyConfig::default());
    let query = "请帮我用欧朋扣得打开仙门问道并查看今天任务";

    // Warm up once, then average 50 queries.
    let _ = retrieve_relevant_entries(query, &idx, &ann, RagBudget::default());
    let runs = 50u32;
    let t0 = Instant::now();
    for _ in 0..runs {
        let hits = retrieve_relevant_entries(query, &idx, &ann, RagBudget::default());
        assert!(hits.iter().any(|h| h.entry.term == "仙盟问道"));
        assert!(hits.iter().any(|h| h.entry.term == "Opencoder"));
    }
    let avg_us = t0.elapsed().as_micros() / u128::from(runs);
    let budget_us: u128 = if cfg!(debug_assertions) {
        10_000
    } else {
        2_000
    };
    assert!(
        avg_us < budget_us,
        "1000-entry Lexicon-RAG query must be < {budget_us} us, got {avg_us} us"
    );
}
