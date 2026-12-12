use super::*;
use crate::annotator;
use crate::dict::Dictionary;
use crate::lexicon;

fn test_annotator() -> PinyinAnnotator {
    let dict = Dictionary::from_tsv(
        "da\t大\t500\nmo\t模\t400\nxing\t型\t400\nzhi\t智\t400\nneng\t能\t400\nti\t体\t400\n\
         zhong\t重\t500\nchong\t重\t400\nqing\t庆\t400\nchong'qing\t重庆\t900\n",
    )
    .expect("dict");
    annotator::build_annotator(&dict)
}

#[test]
fn detects_formats_with_bom_and_crlf() {
    assert_eq!(
        detect_format("\u{FEFF}da'mo'xing\t大模型\t500\r\n"),
        ImportFormat::TsvPinyinFirst
    );
    assert_eq!(
        detect_format("---\r\nname: my\r\n...\r\n大模型\tda mo xing\t500\r\n"),
        ImportFormat::RimeYaml
    );
    assert_eq!(
        detect_format("大模型\tda mo xing\t500\n"),
        ImportFormat::TsvTermFirst
    );
    assert_eq!(
        detect_format("\u{FEFF}# My Terms\r\n- 大模型\r\n1. 智能体\r\n"),
        ImportFormat::PlainWordlist
    );
    assert_eq!(
        detect_format("# ior-lexicon-v1\n大模型\tda'mo'xing\t\tAI\t\t100\tenabled,pinyin\n"),
        ImportFormat::IorLexicon
    );
}

#[test]
fn plain_wordlist_and_markdown_auto_annotate_and_report_failures() {
    let ann = test_annotator();
    let mut lex = lexicon::new();
    let raw = "\u{FEFF}# 词单\r\n- 大模型\r\n1. `重庆`\r\n* 未知字\r\nQwen3\r\n";
    let opts = ImportOptions {
        default_tag: "notes".into(),
        ..ImportOptions::default()
    };
    let report = import_into_lexicon(&mut lex, raw, Some(&ann), &opts);
    assert_eq!(report.format, Some(ImportFormat::PlainWordlist));
    assert_eq!(report.total_rows, 4);
    assert_eq!(report.added.len(), 3);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].line, 4);
    assert!(report.failed[0].reason.contains("unresolved"));

    let dmx = lexicon::get(&lex, "大模型").expect("大模型");
    assert_eq!(dmx.pinyins, vec!["da'mo'xing"]);
    assert_eq!(dmx.tags, vec!["notes"]);
    let cq = lexicon::get(&lex, "重庆").expect("重庆");
    assert_eq!(cq.pinyins[0], "chong'qing");
    let qwen = lexicon::get(&lex, "Qwen3").expect("Qwen3");
    assert_eq!(qwen.pinyins, vec!["qwen"]);
}

#[test]
fn conflict_strategies_skip_overwrite_boost_and_dry_run() {
    let ann = test_annotator();
    let mut lex = lexicon::new();
    let mut existing = lexicon::new_entry("大模型", vec!["da'mo'xing".into()]);
    existing.priority = 200;
    existing.description = "keep me".into();
    lexicon::upsert(&mut lex, existing).unwrap();

    let incoming = "da'mo'xing|da'mu'xing\t大模型\t300\nzhi'neng'ti\t智能体\t150\n";

    // Dry-run must report without mutating target.
    let dry = import_into_lexicon(
        &mut lex,
        incoming,
        Some(&ann),
        &ImportOptions {
            strategy: ImportStrategy::Overwrite,
            dry_run: true,
            ..ImportOptions::default()
        },
    );
    assert_eq!(dry.added.len(), 1);
    assert_eq!(dry.conflicts.len(), 1);
    assert!(lexicon::get(&lex, "智能体").is_none());
    assert_eq!(lexicon::get(&lex, "大模型").unwrap().priority, 200);

    // Skip preserves existing priority and adds new term.
    let skip = import_into_lexicon(
        &mut lex,
        incoming,
        Some(&ann),
        &ImportOptions {
            strategy: ImportStrategy::Skip,
            ..ImportOptions::default()
        },
    );
    assert_eq!(skip.added.len(), 1);
    assert_eq!(skip.conflicts[0].action, ImportStrategy::Skip);
    assert_eq!(lexicon::get(&lex, "大模型").unwrap().priority, 200);
    assert!(lexicon::get(&lex, "智能体").is_some());

    // Boost preserves description, unions pinyins, and bumps priority.
    let boost = import_into_lexicon(
        &mut lex,
        incoming,
        Some(&ann),
        &ImportOptions {
            strategy: ImportStrategy::Boost,
            default_tag: "tech".into(),
            ..ImportOptions::default()
        },
    );
    assert_eq!(boost.conflicts.len(), 2);
    let dmx = lexicon::get(&lex, "大模型").unwrap();
    assert_eq!(dmx.description, "keep me");
    assert_eq!(dmx.priority, 300 + BOOST_PRIORITY_STEP);
    assert!(dmx.pinyins.contains(&"da'mu'xing".to_string()));
    assert!(dmx.tags.contains(&"tech".to_string()));

    // Overwrite replaces description and priority.
    let _ = import_into_lexicon(
        &mut lex,
        "da'mo'xing\t大模型\t777\n",
        Some(&ann),
        &ImportOptions {
            strategy: ImportStrategy::Overwrite,
            ..ImportOptions::default()
        },
    );
    let dmx = lexicon::get(&lex, "大模型").unwrap();
    assert_eq!(dmx.priority, 777);
    assert!(dmx.description.is_empty());
}

#[test]
fn rime_yaml_and_large_list_threshold_warning() {
    let ann = test_annotator();
    let rime = "---\nname: custom\n...\n大模型\tda mo xing\t500\n智能体\t100\n";
    let (entries, report) = parse_external_entries(rime, Some(&ann), &ImportOptions::default());
    assert_eq!(report.format, Some(ImportFormat::RimeYaml));
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].1.pinyins, vec!["zhi'neng'ti"]);
    assert!(report.large_list_warning.is_none());

    let mut big = String::new();
    for i in 0..=LARGE_IMPORT_THRESHOLD {
        big.push_str(&format!("da'mo'xing\t词{i}\t10\n"));
    }
    let (_, big_report) = parse_external_entries(&big, None, &ImportOptions::default());
    assert!(big_report
        .large_list_warning
        .as_deref()
        .is_some_and(|w| w.contains("--to-ior")));
}
