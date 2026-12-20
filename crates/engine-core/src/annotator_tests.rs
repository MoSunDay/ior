use super::*;
use std::path::Path;
use std::time::Instant;

fn sample_dict() -> Dictionary {
    Dictionary::from_tsv(
        "xian\t仙\t500\n\
         meng\t盟\t400\n\
         wen\t问\t800\n\
         dao\t道\t900\n\
         yin\t银\t600\n\
         xing\t行\t900\n\
         hang\t行\t400\n\
         zou\t走\t700\n\
         zhong\t重\t900\n\
         chong\t重\t400\n\
         qing\t庆\t500\n\
         fu\t复\t600\n\
         zhang\t长\t400\n\
         chang\t长\t800\n\
         sheng\t生\t700\n\
         du\t度\t600\n\
         yin'hang\t银行\t8000\n\
         xing'zou\t行走\t7000\n\
         chong'qing\t重庆\t9000\n\
         chong'fu\t重复\t6000\n\
         sheng'zhang\t生长\t5000\n\
         chang'du\t长度\t5000\n\
         yin\t引\t400\n\
         qing\t擎\t350\n\
         qie\t且\t10\n\
         ju\t且\t1000\n",
    )
    .expect("sample dict")
}

#[test]
fn annotates_plain_chinese_and_polyphonic_phrases_contextually() {
    let ann = build_annotator(&sample_dict());
    assert!(char_count(&ann) >= 15);
    assert!(phrase_count(&ann) >= 6);

    let xm = annotate_term(&ann, "仙盟问道", 4);
    assert_eq!(xm.primary.as_deref(), Some("xian'meng'wen'dao"));
    assert!(xm.unresolved.is_empty());

    assert_eq!(
        annotate_term(&ann, "重庆银行", 4).primary.as_deref(),
        Some("chong'qing'yin'hang")
    );
    assert_eq!(
        annotate_term(&ann, "重复行走", 4).primary.as_deref(),
        Some("chong'fu'xing'zou")
    );
    assert_eq!(
        annotate_term(&ann, "生长长度", 4).primary.as_deref(),
        Some("sheng'zhang'chang'du")
    );
}

#[test]
fn surfaces_polyphonic_alternatives_and_filters_rare_noise_readings() {
    let ann = build_annotator(&sample_dict());
    // Single polyphonic character surfaces both readings above 5% share.
    let xing = annotate_term(&ann, "行", 4);
    assert_eq!(xing.candidates, vec!["xing", "hang"]);

    // `且` has `ju` (1000) vs `qie` (10 < 5% of 1010): noise reading filtered.
    let qie = annotate_term(&ann, "且", 4);
    assert_eq!(qie.candidates, vec!["ju"]);

    // Coined phrase containing polyphonic char returns multiple combinations.
    let coined = annotate_term(&ann, "重道", 4);
    assert_eq!(coined.primary.as_deref(), Some("zhong'dao"));
    assert!(coined.candidates.contains(&"chong'dao".to_string()));
}

#[test]
fn handles_english_mixed_script_digits_and_punctuation() {
    let ann = build_annotator(&sample_dict());

    assert_eq!(
        annotate_term(&ann, "Opencoder", 4).primary.as_deref(),
        Some("opencoder")
    );
    assert_eq!(
        annotate_term(&ann, "Qwen3-ASR", 4).primary.as_deref(),
        Some("qwen'asr")
    );
    assert_eq!(
        annotate_term(&ann, "vLLM 引擎", 4).primary.as_deref(),
        Some("vllm'yin'qing")
    );
    assert_eq!(
        annotate_term(&ann, "仙盟2026", 4).primary.as_deref(),
        Some("xian'meng")
    );

    // Pure digits/symbols produce no typable key and no false unresolved Hanzi.
    let digits = annotate_term(&ann, "2026-12", 4);
    assert_eq!(digits.primary, None);
    assert!(digits.candidates.is_empty());
    assert!(digits.unresolved.is_empty());
}

#[test]
fn reports_unresolved_characters_cleanly() {
    let ann = build_annotator(&sample_dict());
    let res = annotate_term(&ann, "仙龘问道龘", 4);
    assert_eq!(res.primary, None);
    assert!(res.candidates.is_empty());
    assert_eq!(res.unresolved, vec!['龘']);
}

#[test]
fn text_char_readings_disambiguates_phrases_for_voice_correction() {
    let ann = build_annotator(&sample_dict());
    let readings = text_char_readings(&ann, "去重庆银行!");
    assert_eq!(readings.len(), 6);
    assert!(readings[0].1.is_empty()); // '去' not in sample_dict
    assert_eq!(readings[1], ('重', vec!["chong".into(), "zhong".into()]));
    assert_eq!(readings[2], ('庆', vec!["qing".into()]));
    assert_eq!(readings[3], ('银', vec!["yin".into()]));
    assert_eq!(readings[4], ('行', vec!["hang".into(), "xing".into()]));
    assert_eq!(readings[5], ('!', Vec::<String>::new()));
}

#[test]
fn real_core_ior_annotates_fast_when_present() {
    let core_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/dicts/core.ior");
    let Ok(bytes) = std::fs::read(&core_path) else {
        return;
    };
    let dict = Dictionary::from_ior_bytes(&bytes).expect("core.ior parses");
    let ann = build_annotator(&dict);
    assert!(char_count(&ann) > 5_000);

    let t0 = Instant::now();
    let xm = annotate_term(&ann, "仙盟问道", 4);
    let elapsed = t0.elapsed();
    assert_eq!(xm.primary.as_deref(), Some("xian'meng'wen'dao"));
    let budget_ms: u128 = if cfg!(debug_assertions) { 200 } else { 20 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "took {:?} (budget {budget_ms} ms)",
        elapsed
    );

    assert_eq!(
        annotate_term(&ann, "重庆银行", 4).primary.as_deref(),
        Some("chong'qing'yin'hang")
    );
    assert_eq!(
        annotate_term(&ann, "千问语音模型", 4).primary.as_deref(),
        Some("qian'wen'yu'yin'mo'xing")
    );
}
