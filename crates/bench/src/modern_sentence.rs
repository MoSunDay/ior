//! Modern Chinese whole-sentence decoding accuracy and latency benchmark.
//!
//! Evaluates `engine-core`'s beam search against real `core.ior` (+ optional
//! domain `.ior` packs) and `core.gram` on modern everyday, AI/LLM, dev, and
//! office sentences (>= 8 syllables each).

use std::path::Path;

use engine_core::config::FuzzyConfig;
use engine_core::decoder;
use engine_core::dict::Dictionary;
use engine_core::lm;

use crate::synth;

const BENCH_RUNS: usize = 20;

/// `(raw_pinyin, expected_hanzi)` modern sentence benchmark pairs (16 cases:
/// 12 domain/everyday sentences + 4 unseen generalization sentences, all >= 8
/// syllables continuous unspaced pinyin).
pub const MODERN_SENTENCES: &[(&str, &str)] = &[
    (
        "jintiantianqibucuowomenquhekafei",
        "今天天气不错我们去喝咖啡",
    ),
    ("womenyongdamoxingzuoyuyinshibie", "我们用大模型做语音识别"),
    (
        "hexinfuwubushudaoyunyuanshengrongqi",
        "核心服务部署到云原生容器",
    ),
    (
        "zhegeshurufazhichigerencikurechongzai",
        "这个输入法支持个人词库热重载",
    ),
    ("mingtianshangwukaixuqiupingshenhui", "明天上午开需求评审会"),
    (
        "qingchakandaimacangkuhedanyuanceshi",
        "请查看代码仓库和单元测试",
    ),
    (
        "xiangliangshujukuhejiansuozengqianghenhaoyong",
        "向量数据库和检索增强很好用",
    ),
    (
        "zhegejidudehexinzhibiaoyoutisheng",
        "这个季度的核心指标有提升",
    ),
    (
        "zhoumozuogaotiequhangzhouwanliangtian",
        "周末坐高铁去杭州玩两天",
    ),
    (
        "zhetaidiannaoxiancunhendashihebendibushu",
        "这台电脑显存很大适合本地部署",
    ),
    (
        "qingbahuiyijiyaozhenglichengdaibanshixiang",
        "请把会议纪要整理成待办事项",
    ),
    (
        "tongguohuidufabuhebanbenhuigunbaozhenggaokeyong",
        "通过灰度发布和版本回滚保证高可用",
    ),
    // Unseen generalization sentences (not present in modern-corpus.txt)
    (
        "woxiangmaiyitaixindezhediepingshouji",
        "我想买一台新的折叠屏手机",
    ),
    (
        "mingtianwanshangyiqichihuoguozenmeyang",
        "明天晚上一起吃火锅怎么样",
    ),
    (
        "zhegexiangmudejiagoushejihenqingxi",
        "这个项目的架构设计很清晰",
    ),
    (
        "bangwokanyixiazhegejiekoudefanhuizhi",
        "帮我看一下这个接口的返回值",
    ),
];

/// Summary metrics for [`run_suite`].
pub struct SuiteReport {
    pub rows: Vec<(String, String)>,
}

/// Loads `dict_paths` (overlaid in order) and `gram_path`, then evaluates
/// whole-sentence decoding accuracy and P50/P99 latency.
pub fn run_suite(dict_paths: &[&Path], gram_path: &Path) -> Result<SuiteReport, String> {
    let mut layer_bufs = Vec::with_capacity(dict_paths.len());
    for path in dict_paths {
        let bytes = std::fs::read(path)
            .map_err(|err| format!("cannot read '{}': {err}", path.display()))?;
        layer_bufs.push(bytes);
    }
    let layer_slices: Vec<&[u8]> = layer_bufs.iter().map(Vec::as_slice).collect();
    let (dict_secs, dict) = crate::timed(|| Dictionary::from_ior_layers(&layer_slices));
    let dict = dict?;

    let gram_bytes = std::fs::read(gram_path)
        .map_err(|err| format!("cannot read '{}': {err}", gram_path.display()))?;
    let (gram_secs, model) = crate::timed(|| lm::from_gram_bytes(&gram_bytes));
    let model = model?;

    let fuzzy = FuzzyConfig::default();
    let mut exact_hits = 0usize;
    let mut matched_chars = 0usize;
    let mut total_chars = 0usize;
    let mut latencies = Vec::new();
    let mut detail_rows = Vec::new();

    for &(raw, expected) in MODERN_SENTENCES {
        let first = decoder::candidates_with_lm(&dict, None, Some(&model), &fuzzy, raw, 10);
        let top = first.first().map(|c| c.text.as_str()).unwrap_or("");
        let exact = top == expected;
        if exact {
            exact_hits += 1;
        }
        let exp_chars: Vec<char> = expected.chars().collect();
        let top_chars: Vec<char> = top.chars().collect();
        let common = exp_chars
            .iter()
            .zip(top_chars.iter())
            .filter(|(a, b)| a == b)
            .count();
        matched_chars += common;
        total_chars += exp_chars.len();

        for _ in 0..BENCH_RUNS {
            let (secs, cands) = crate::timed(|| {
                decoder::candidates_with_lm(&dict, None, Some(&model), &fuzzy, raw, 10)
            });
            std::hint::black_box(cands.len());
            latencies.push(secs);
        }
        let mark = if exact { "EXACT" } else { "DIFF " };
        detail_rows.push((format!("  [{mark}] {expected}"), format!("-> {top}")));
    }

    let char_accuracy_pct = if total_chars == 0 {
        0.0
    } else {
        matched_chars as f64 * 100.0 / total_chars as f64
    };
    let mut rows = vec![
        (
            "dict layers load".into(),
            format!(
                "{} ms ({} layer(s), {} keys)",
                synth::millis(dict_secs),
                dict_paths.len(),
                dict.len()
            ),
        ),
        (
            "gram model load".into(),
            format!(
                "{} ms ({:.2} MiB)",
                synth::millis(gram_secs),
                gram_bytes.len() as f64 / (1024.0 * 1024.0)
            ),
        ),
        (
            "exact sentence accuracy".into(),
            format!(
                "{exact_hits}/{} ({:.1}%)",
                MODERN_SENTENCES.len(),
                exact_hits as f64 * 100.0 / MODERN_SENTENCES.len() as f64
            ),
        ),
        (
            "character accuracy".into(),
            format!("{matched_chars}/{total_chars} ({char_accuracy_pct:.1}%)"),
        ),
        (
            "beam decode P50 / P99".into(),
            format!(
                "{} / {} ms",
                synth::millis(synth::median(&latencies)),
                synth::millis(synth::percentile(&latencies, 99.0))
            ),
        ),
    ];
    rows.extend(detail_rows);
    Ok(SuiteReport { rows })
}

/// Optional default scenario `[5]` when repo `data/dicts/` assets exist.
pub fn default_repo_scenario() -> Option<Vec<(String, String)>> {
    let core = Path::new("data/dicts/core.ior");
    let gram = Path::new("data/dicts/core.gram");
    if !core.exists() || !gram.exists() {
        return None;
    }
    let mut layers: Vec<&Path> = vec![core];
    for domain in [
        "data/dicts/domain-it-ai.ior",
        "data/dicts/domain-office.ior",
        "data/dicts/domain-daily.ior",
    ] {
        let p = Path::new(domain);
        if p.exists() {
            layers.push(p);
        }
    }
    match run_suite(&layers, gram) {
        Ok(report) => Some(report.rows),
        Err(err) => Some(vec![("error".into(), err)]),
    }
}
