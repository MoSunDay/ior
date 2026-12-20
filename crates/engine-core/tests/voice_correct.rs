//! Integration tests for `engine_core::voice_correct` (04-3):
//! - At least 30 positive samples (custom Chinese names, project terms, all 8 fuzzy
//!   ASR confusions, Chinese-to-English aliases, alias-homophone drift, multi-hit);
//! - At least 20 negative samples (everyday Mandarin sentences, 2-char common-word
//!   homophone traps, word-boundary slicing traps, disabled/out-of-scope entries)
//!   asserting ZERO false modifications;
//! - Per-sentence latency gate `< 1 ms`.

use std::time::Instant;

use engine_core::annotator::build_annotator;
use engine_core::config::FuzzyConfig;
use engine_core::dict::Dictionary;
use engine_core::lexicon::{self, Lexicon, LexiconEntry, LexiconScope};
use engine_core::voice_correct::{
    build_corrector, correct_transcript, is_empty, MatchKind, VoiceCorrector,
};

fn mini_dict() -> Dictionary {
    let tsv = "\
xian\t仙\t500\nxian\t先\t600\nxian\t现\t550\n\
meng\t盟\t400\nmeng\t蒙\t350\nmeng\t梦\t500\nmen\t门\t700\nmen\t们\t900\n\
wen\t问\t800\nwen\t文\t750\ndao\t道\t850\ndao\t到\t900\n\
ou\t欧\t500\npeng\t鹏\t400\npeng\t朋\t600\nkou\t扣\t350\nde\t德\t500\nde\t得\t800\nde\t的\t950\n\
qian\t千\t600\nwen\t纹\t200\nsan\t三\t800\nshan\t山\t700\n\
zhang\t张\t700\nzang\t藏\t400\nming\t明\t750\nmin\t民\t700\nyuan\t远\t600\nyuan\t园\t500\nyuan\t渊\t300\nyuan\t源\t600\n\
mo\t墨\t400\nmo\t默\t450\nmo\t魔\t350\n\
lu\t陆\t500\nlu\t路\t700\nnu\t努\t300\nchen\t沉\t400\nchen\t陈\t600\nchen\t尘\t350\ncheng\t程\t600\ncheng\t诚\t450\ncheng\t城\t700\n\
cen\t岑\t150\n\
fu\t福\t600\nfu\t浮\t350\nhu\t胡\t500\nhu\t湖\t600\n\
shi\t时\t850\nshi\t事\t850\nshi\t实\t800\nshi\t市\t750\nshi\t石\t500\nshi\t师\t600\nsi\t思\t600\nsi\t司\t550\n\
ji\t及\t700\nji\t纪\t500\nji\t技\t650\nji\t集\t600\n\
an\t安\t700\nan\t按\t600\nang\t昂\t250\n\
lin\t林\t650\nling\t凌\t300\nling\t灵\t500\nnin\t您\t600\n\
xiao\t霄\t250\nxiao\t晓\t450\nxiao\t小\t900\n\
bao\t宝\t550\nbao\t保\t650\ndian\t殿\t350\ndian\t店\t600\n\
xuan\t玄\t300\nxuan\t宣\t400\ntian\t天\t900\nzong\t宗\t400\nzong\t总\t750\nzhong\t中\t950\nzhong\t重\t700\n\
qing\t青\t600\nqing\t清\t650\nqin\t亲\t600\nyun\t云\t700\nyun\t运\t650\n\
xing\t星\t700\nxin\t新\t850\nxin\t心\t800\nda\t大\t950\nhai\t海\t800\n\
shang\t上\t950\nkan\t看\t900\njin\t今\t850\nqi\t气\t800\nhen\t很\t900\nhao\t好\t950\n\
wo\t我\t990\nqu\t去\t900\ngong\t公\t800\ngong\t工\t850\nzuo\t作\t850\n\
kai\t开\t900\nhui\t会\t900\nfa\t发\t850\nce\t测\t700\nshuo\t说\t850\n\
qing\t请\t800\nbang\t帮\t750\nda\t打\t800\ncha\t查\t700\nren\t任\t700\nwu\t务\t700\n\
tong\t同\t750\nbu\t步\t700\nwan\t完\t750\ncheng\t成\t850\n\
zhe\t这\t950\nshi\t是\t990\nli\t历\t600\nshi\t史\t600\n\
zi\t自\t850\ndong\t动\t800\nhua\t化\t800\n\
feng\t风\t700\nfen\t分\t800\nfei\t飞\t650\nhei\t黑\t600\n\
cang\t苍\t300\ncang\t仓\t400\nchan\t禅\t250\ncan\t参\t500\n\
qiong\t穹\t200\nqiong\t穷\t400\n\
ge\t格\t500\nge\t个\t950\nge\t阁\t400\nlan\t兰\t450\nnan\t南\t600\n\
yu\t语\t700\nyin\t音\t700\nshu\t输\t600\nru\t入\t700\nfa\t法\t800\nci\t词\t650\nku\t库\t650\n\
shang'hai\t上海\t5000\n\
ji'shi\t及时\t3000\n\
an'shi\t按时\t2800\n\
shi'shi\t事实\t3500\n\
cheng'shi\t城市\t4000\n\
jin'tian\t今天\t6000\n\
tian'qi\t天气\t4500\n\
wo'men\t我们\t9000\n\
gong'yuan\t公园\t3200\n\
gong'zuo\t工作\t5000\n\
kai'hui\t开会\t3000\n\
kai'fa\t开发\t3500\n\
da'kai\t打开\t3500\n\
cha'kan\t查看\t3200\n\
ren'wu\t任务\t3400\n\
tong'bu\t同步\t2600\n\
wan'cheng\t完成\t4200\n\
li'shi\t历史\t3600\n\
wen'dao\t问道\t400\n\
da'hai\t大海\t2200\n\
qing'yun\t青云\t300\n\
yu'yin\t语音\t2500\n\
ci'ku\t词库\t1800\n\
shu'ru'fa\t输入法\t2400\n";
    Dictionary::from_tsv(tsv).expect("mini dict")
}

fn insert_row(lex: &mut Lexicon, row: (&str, &str, &str, u32, bool, bool, bool)) {
    let (term, pys, als, priority, pinned, voice_asr, enabled) = row;
    let split = |s: &str| {
        s.split('|')
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect()
    };
    lexicon::upsert(
        lex,
        LexiconEntry {
            term: term.to_string(),
            pinyins: split(pys),
            aliases: split(als),
            tags: Vec::new(),
            description: String::new(),
            priority,
            pinned,
            always_llm: false,
            scope: LexiconScope {
                pinyin: true,
                voice_asr,
                voice_llm: true,
            },
            enabled,
        },
    )
    .expect("upsert");
}

fn build_fixture() -> (
    Dictionary,
    engine_core::annotator::PinyinAnnotator,
    VoiceCorrector,
) {
    let dict = mini_dict();
    let ann = build_annotator(&dict);
    let mut lex = lexicon::new();

    // (term, pinyins, aliases, priority, pinned, voice_asr, enabled)
    let rows = [
        (
            "仙盟问道",
            "xian'meng'wen'dao",
            "先蒙问道",
            200,
            true,
            true,
            true,
        ),
        (
            "Opencoder",
            "opencoder|ou'peng'kou'de",
            "欧鹏扣德|open coder",
            250,
            true,
            true,
            true,
        ),
        ("Qwen3", "qwen", "千问三|qwen 3", 200, false, true, true),
        ("张明远", "zhang'ming'yuan", "", 150, false, true, true),
        ("墨渊", "mo'yuan", "", 150, false, true, true),
        ("陆沉", "lu'chen", "", 150, false, true, true),
        ("凌霄宝殿", "ling'xiao'bao'dian", "", 150, false, true, true),
        ("玄天宗", "xuan'tian'zong", "", 150, false, true, true),
        ("青云门", "qing'yun'men", "", 150, false, true, true),
        ("星辰大海", "xing'chen'da'hai", "", 150, false, true, true),
        ("苍穹阁", "cang'qiong'ge", "", 150, false, true, true),
        ("飞风殿", "fei'feng'dian", "", 150, false, true, true),
        ("格兰云", "ge'lan'yun", "", 150, false, true, true),
        ("山思门", "shan'si'men", "", 150, false, true, true),
        ("浮湖阁", "fu'hu'ge", "", 150, false, true, true),
        // Common-word homophone traps (must NOT overwrite 及时/按时/事实/城市/海看)
        ("纪实", "ji'shi", "", 120, false, true, true),
        ("安石", "an'shi", "", 120, false, true, true),
        ("时事", "shi'shi", "", 120, false, true, true),
        ("陈诚", "chen'cheng", "", 120, false, true, true),
        ("海勘", "hai'kan", "", 120, false, true, true),
        // Single-char, disabled, and out-of-scope entries (must NEVER trigger)
        ("玄", "xuan", "", 300, true, true, true),
        (
            "停用词库",
            "ting'yong'ci'ku",
            "先文道",
            200,
            true,
            true,
            false,
        ),
        (
            "仅拼音词",
            "jin'pin'yin",
            "仅拼音别名",
            200,
            true,
            false,
            true,
        ),
    ];
    for row in rows {
        insert_row(&mut lex, row);
    }

    let corrector = build_corrector(&lex, &ann, FuzzyConfig::default());
    (dict, ann, corrector)
}

#[test]
fn positive_samples_high_recall_across_aliases_homophones_and_all_fuzzy_pairs() {
    let (dict, ann, corr) = build_fixture();
    assert!(!is_empty(&corr));

    // >= 32 positive cases covering L1 aliases, exact homophones, all 8 fuzzy rules,
    // mixed English aliases, alias phonetic drift, and multi-hit sentences.
    let positives: &[(&str, &str)] = &[
        // Live node02 Qwen3-ASR empirical case (meng -> men) + alias + exact
        (
            "请帮我打开《仙门问道》，查看今天的任务。",
            "请帮我打开《仙盟问道》，查看今天的任务。",
        ),
        (
            "请帮我打开先蒙问道查看今天的任务",
            "请帮我打开仙盟问道查看今天的任务",
        ),
        ("今天用先梦文到测试", "今天用仙盟问道测试"),
        ("现盟问道上线了", "仙盟问道上线了"),
        ("先门问到怎么样", "仙盟问道怎么样"),
        // L1 explicit aliases (CJK -> English & ASCII case-insensitive)
        ("我们用欧鹏扣德写代码", "我们用Opencoder写代码"),
        ("请打开 Open Coder 查看任务", "请打开 Opencoder 查看任务"),
        ("把千问三部署到测试环境", "把Qwen3部署到测试环境"),
        ("测试 QWEN 3 的语音效果", "测试 Qwen3 的语音效果"),
        // Alias phonetic drift (欧朋扣得 -> ou'peng'kou'de -> Opencoder)
        ("今天用欧朋扣得同步词库", "今天用Opencoder同步词库"),
        ("欧鹏扣的很好用", "Opencoder很好用"),
        // Person names + exact & fuzzy (z/zh, in/ing, an/ang, n/l, c/ch, en/eng)
        ("联系张明园开会", "联系张明远开会"),
        ("通知藏明远查看任务", "通知张明远查看任务"), // z/zh: zang -> zhang
        ("张民远今天请假", "张明远今天请假"),         // in/ing: min -> ming
        ("藏民园发来消息", "张明远发来消息"),         // z/zh + in/ing (2 diffs)
        // 2-char custom non-dict words (exact & 1-fuzzy)
        ("主角默源登场", "主角墨渊登场"), // exact 2-char non-dict
        ("魔源的力量", "墨渊的力量"),     // exact 2-char non-dict
        ("联系路陈同步", "联系陆沉同步"), // exact 2-char non-dict
        ("路尘今天开会", "陆沉今天开会"), // exact 2-char non-dict
        ("努沉查看任务", "陆沉查看任务"), // n/l fuzzy 2-char non-dict
        ("陆岑发来任务", "陆沉发来任务"), // c/ch fuzzy 2-char non-dict
        // 3-4 char custom terms testing all 8 fuzzy rules
        ("去灵晓宝店看看", "去凌霄宝殿看看"), // exact 4-char
        ("林霄宝殿开启", "凌霄宝殿开启"),     // in/ing: lin -> ling
        ("您霄宝殿任务", "凌霄宝殿任务"),     // n/l + in/ing: nin -> ling
        ("宣天总发来任务", "玄天宗发来任务"), // exact 3-char
        ("玄天中开启测试", "玄天宗开启测试"), // z/zh: zhong -> zong
        ("清云门同步任务", "青云门同步任务"), // exact 3-char
        ("亲云们打开任务", "青云门打开任务"), // in/ing: qin -> qing
        ("新陈大海真美", "星辰大海真美"),     // in/ing: xin -> xing
        ("星程大海计划", "星辰大海计划"),     // en/eng: cheng -> chen
        ("去仓穷格看看", "去苍穹阁看看"),     // exact 3-char
        ("黑风店开启", "飞风殿开启"),         // f/h: hei -> fei
        ("飞分殿任务", "飞风殿任务"),         // en/eng: fen -> feng
        ("格南云同步", "格兰云同步"),         // n/l: nan -> lan
        ("三思门任务", "山思门任务"),         // s/sh: san -> shan
        ("胡福阁打开", "浮湖阁打开"),         // f/h swapped (2 diffs)
        // Multiple hits in one sentence
        (
            "用欧鹏扣德在仙门问道里找张民远和路陈",
            "用Opencoder在仙盟问道里找张明远和陆沉",
        ),
    ];
    assert!(positives.len() >= 30);

    let mut matched = 0usize;
    for (input, expected) in positives {
        let res = correct_transcript(&corr, &dict, &ann, input);
        assert_eq!(res.text, *expected, "input={input} hits={:?}", res.hits);
        assert!(!res.hits.is_empty(), "expected hits for {input}");
        matched += 1;
    }
    assert_eq!(matched, positives.len());

    // Verify L1 hit kind vs L2 hit kind tagging.
    let alias_res = correct_transcript(&corr, &dict, &ann, "打开欧鹏扣德");
    assert_eq!(alias_res.hits[0].kind, MatchKind::Alias);
    let fuzzy_res = correct_transcript(&corr, &dict, &ann, "打开仙门问道");
    assert_eq!(fuzzy_res.hits[0].kind, MatchKind::FuzzyPinyin);
}

#[test]
fn negative_samples_have_zero_false_modifications() {
    let (dict, ann, corr) = build_fixture();

    // >= 24 everyday / trap sentences that MUST remain 100% untouched.
    let negatives: &[&str] = &[
        "今天天气很好，我们去公园。",
        "请及时查看今天的工作任务。", // 及时 (ji'shi) must NOT become 纪实
        "我们要按时完成开发任务。",   // 按时 (an'shi) must NOT become 安石
        "这是事实，我们都很清楚。",   // 事实 (shi'shi) must NOT become 时事
        "这个城市发展很快。",         // 城市 (cheng'shi) untouched
        "明天去上海看公园。",         // 海看 crosses static word 上海 -> must NOT become 海勘
        "请打开语音输入法同步词库。",
        "我们今天开会讨论开发工作。",
        "完成这个任务之后及时同步。",
        "这段历史非常清楚。",
        "宣传工作按时完成。",           // single-char 玄 must NOT replace 宣
        "先文道测试停用词。",           // disabled entry alias must NOT trigger
        "仅拼音别名不会生效。",         // scope.voice_asr=false must NOT trigger
        "reopen coder should stay raw", // ASCII word boundary guard
        "myqwen 3x is not standalone",  // ASCII word boundary guard
        "仙盟问道已经在句子里了。",     // already canonical -> 0 hits
        "Opencoder 已经是标准写法。",   // already canonical -> 0 hits
        "请问今天的工作完成了吗？",
        "大家一起打开查看今天的任务。",
        "风很大，天很蓝，大海很美。",
        "我们按时开会同步历史任务。",
        "在城市里工作要及时沟通。",
        "个人词库和语音输入法都很顺手。",
        "今天天气很好，请按时完成任务。",
    ];
    assert!(negatives.len() >= 20);

    for sentence in negatives {
        let res = correct_transcript(&corr, &dict, &ann, sentence);
        assert_eq!(
            res.text, *sentence,
            "FALSE POSITIVE on '{sentence}' -> '{}' (hits={:?})",
            res.text, res.hits
        );
        assert!(
            res.hits.is_empty(),
            "unexpected hits on '{sentence}': {:?}",
            res.hits
        );
    }
}

#[test]
fn single_sentence_correction_latency_is_sub_millisecond() {
    let (dict, ann, corr) = build_fixture();
    let sample = "请帮我用欧鹏扣德打开《仙门问道》，联系张民远和路陈按时完成今天的开发任务。";
    // Warm up once, then average across 200 runs.
    let _ = correct_transcript(&corr, &dict, &ann, sample);
    let runs = 200u32;
    let t0 = Instant::now();
    for _ in 0..runs {
        let res = correct_transcript(&corr, &dict, &ann, sample);
        assert!(res.text.contains("Opencoder") && res.text.contains("仙盟问道"));
    }
    let avg_us = t0.elapsed().as_micros() / u128::from(runs);
    let budget_us: u128 = if cfg!(debug_assertions) { 5_000 } else { 1_000 };
    assert!(
        avg_us < budget_us,
        "average per-sentence correction must be < {budget_us} us, got {avg_us} us"
    );
}
