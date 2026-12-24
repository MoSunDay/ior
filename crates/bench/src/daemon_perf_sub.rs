//! Sub-stage profiling helpers for `ior-bench --daemon-perf`:
//! - Linux `/proc/self/status` + `/proc/self/smaps_rollup` working-set sampler;
//! - 200-key realistic dictionary query latency & RSS page-fault probe;
//! - `ior-cui` candidate (cold / warm-shell / hover / BGRA export) and
//!   60fps Siri voice (dynamic / base-copy / BGRA export) sub-stage timings.

use std::time::Instant;

use engine_core::dict::Dictionary;
use ior_cui::canvas::{copy_bgra_bytes, new_canvas};
use ior_cui::layout::compute_layout;
use ior_cui::model::{
    AudioEnergy, CandidateModel, CuiFrameInput, CuiPanelModel, HitTarget, VoiceBlock,
    VoiceCardModel,
};
use ior_cui::render_cache::{self, RenderCache};
use ior_cui::theme::{SiriPhase, ThemeMode};

use crate::synth;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MemSample {
    pub(crate) vm_rss_kb: u64,
    pub(crate) rss_anon_kb: u64,
    pub(crate) rss_file_kb: u64,
    pub(crate) file_pmd_kb: u64,
}

pub(crate) fn sample_self_mem() -> MemSample {
    #[cfg(target_os = "linux")]
    {
        let mut out = MemSample::default();
        if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("VmRSS:") {
                    out.vm_rss_kb = parse_kb(rest);
                } else if let Some(rest) = line.strip_prefix("RssAnon:") {
                    out.rss_anon_kb = parse_kb(rest);
                } else if let Some(rest) = line.strip_prefix("RssFile:") {
                    out.rss_file_kb = parse_kb(rest);
                }
            }
        }
        if let Ok(rollup) = std::fs::read_to_string("/proc/self/smaps_rollup") {
            for line in rollup.lines() {
                if let Some(rest) = line.strip_prefix("FilePmdMapped:") {
                    out.file_pmd_kb = parse_kb(rest);
                }
            }
        }
        out
    }
    #[cfg(not(target_os = "linux"))]
    {
        MemSample::default()
    }
}

#[cfg(target_os = "linux")]
fn parse_kb(raw: &str) -> u64 {
    raw.split_whitespace()
        .next()
        .and_then(|tok| tok.parse::<u64>().ok())
        .unwrap_or(0)
}

pub(crate) fn fmt_mib(kb: u64) -> String {
    format!("{:.2} MiB", kb as f64 / 1024.0)
}

pub(crate) fn fmt_bytes_mib(bytes: usize) -> String {
    format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
}

pub(crate) fn bench_samples<F, R>(warmup: usize, runs: usize, mut f: F) -> (f64, f64)
where
    F: FnMut() -> R,
{
    for _ in 0..warmup {
        std::hint::black_box(f());
    }
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        std::hint::black_box(f());
        times.push(t0.elapsed().as_secs_f64());
    }
    (synth::median(&times), synth::percentile(&times, 99.0))
}

/// Deterministic 200-key realistic pinyin query workload spanning a..z to
/// measure `DictImage` single-key lookup speed and RSS page-touch growth.
const REALISTIC_KEYS_RAW: &str = "\
a ai an'quan ba bai'du ban'gong bao'gao bei'jing ben'di bi'jiao bian'cheng biao'zhun bu'cuo bu'shi \
cai'dan can'shu ce'shi cha'xun chan'pin chang'jing cheng'xu chi'fan chu'li chuang'jian ci'ku cong \
cuo'wu da'jia da'mo'xing dai'ma dan'yuan dang'qian dao'ru de deng'lu di'zhi dian'nao diao'yong \
ding'yi dong'tai dou du'qu duan'kou dui'xiang duo'ge er'qie fa'bu fa'song fan'hui fang'an fang'fa \
fei'chang fen'xi fu'wu fu'wu'qi gai'bian gan'jue gao'xiao ge'ren geng'xin gong'ju gong'neng gong'si \
gong'zuo gou'jian gu'zhang guan'li gui'ze guo'cheng hai'shi han'shu hang'zhou hao he he'xin hen'hao \
hou'tai hu'lian'wang hua'mian huan'jing hui'yi huo'qu ji'chu ji'suan ji'shu ji'lu jia'gou jia'zai \
jian'cha jian'dan jian'kong jiao'hu jie'guo jie'kou jie'jue jin'tian jin'cheng jing'du jiu'shi \
ju'ti ka'fei kai'fa kai'shi kan'yi'xia ke'hu ke'yi kong'zhi kuai'su kuang'jia la'ji lai lao'shi \
lei'xing li'jie lian'jie liang'hua lie'biao lin'shi liu'cheng lu'jing luo'ji ma man'zu mei'you \
men'jin mi'ma mian'ban miao'shu ming'ling ming'tian mo'kuai mo'ren mo'shi mu'biao mu'lu na'ge \
nei'cun nei'rong neng'gou ni'hao nian pai'xu pan'duan pei'zhi ping'tai ping'shen qi'dong qi'ta \
qian'duan qiang'da qie'huan qing'chu qing'qiu quan'bu que'ren ran'hou ren'wu ri'zhi rong'qi ru'guo \
ruan'jian shan'chu shang'wu she'ji she'zhi shen'du sheng'cheng shi'jian shi'xian shi'yong shou'ji \
shu'ju shu'ju'ku shu'ru'fa shuang'pin shun'xu suan'fa suo'yin ti'gao ti'jiao tian'qi tiao'shi \
tong'bu tong'guo tui'chu wan'cheng wang'luo wei'hu wen'jian wen'ti wo'men xi'tong xian'shi xiang'mu \
xiao'lv xie'yi xin'xi xing'neng xu'qiu xuan'ze yan'zheng yi'jing ying'yong yong'hu you'hua yu'yin \
yuan'ma yun'xing zai zeng'jia zheng'chang zhi'chi zhi'xing zhong'guo zhong'wen zhu'yi zhuan'huan \
zhuang'tai zi'dong zi'yuan zong'jie zu'jian zui'hou zuo'ye";

pub(crate) fn bench_dict_working_set(dict: &Dictionary) -> (MemSample, f64, f64) {
    let keys: Vec<&str> = REALISTIC_KEYS_RAW.split_whitespace().collect();
    // First pass touches pages cleanly and measures working-set RSS after realistic queries.
    let mut hits = 0usize;
    for &k in &keys {
        if dict.lookup_top(k).is_some() {
            hits += 1;
        }
    }
    for pref in ["nih", "jint", "shuj", "kaif", "zho", "xuan", "yuy", "dian"] {
        hits += dict.lookup_prefix(pref, 20).len();
    }
    for init in ["nh", "jt", "sjk", "kf", "zg", "xt", "yy", "dn"] {
        hits += dict.lookup_initials(init, 20).len();
    }
    std::hint::black_box(hits);
    let mem_after = sample_self_mem();

    let (p50, p99) = bench_samples(2, 25, || {
        let mut sum = 0u64;
        for &k in &keys {
            if let Some((_, freq)) = dict.lookup_top(k) {
                sum += u64::from(freq);
            }
        }
        sum
    });
    let per_key_p50 = p50 / keys.len() as f64;
    let per_key_p99 = p99 / keys.len() as f64;
    (mem_after, per_key_p50, per_key_p99)
}

pub(crate) fn bench_cui_render() -> Vec<(String, String)> {
    let model_a = CuiPanelModel::Candidate(CandidateModel {
        preedit: "jin'tian'tian'qi'bu'cuo".into(),
        aux: String::new(),
        candidates: vec![
            "今天天气不错".into(),
            "今天天气".into(),
            "今天".into(),
            "今".into(),
            "金".into(),
        ],
        page_current: 1,
        page_total: 8,
        delete_mode: false,
        pin_mode: false,
        full_width: false,
        ascii_mode: false,
    });
    let model_b = CuiPanelModel::Candidate(CandidateModel {
        preedit: "jin'tian'tian'qi'bu'cuo".into(),
        aux: String::new(),
        candidates: vec![
            "今天天气挺好".into(),
            "今天天气".into(),
            "近期".into(),
            "紧".into(),
            "近".into(),
        ],
        page_current: 2,
        page_total: 8,
        delete_mode: false,
        pin_mode: false,
        full_width: false,
        ascii_mode: false,
    });
    let scene_a = compute_layout(&model_a);
    let scene_b = compute_layout(&model_b);
    let mut canvas = new_canvas(scene_a.logical_w, scene_a.logical_h, 2.0);
    let mut cache = RenderCache::default();
    let mut bgra_out = Vec::new();
    let input = CuiFrameInput {
        theme: ThemeMode::Dark,
        opacity: 0.92,
        scale: 2.0,
        time_sec: 0.0,
        energy: AudioEnergy::default(),
        hovered: HitTarget::None,
        fade_alpha: 1.0,
        siri_palette_override: None,
    };

    let (cand_cold_p50, cand_cold_p99) = bench_samples(3, 25, || {
        render_cache::clear_cache(&mut cache);
        render_cache::render_scene_cached(&mut cache, &mut canvas, &scene_a, &input);
        canvas.pixels.len()
    });
    let mut flip = false;
    let (cand_shell_p50, cand_shell_p99) = bench_samples(3, 25, || {
        flip = !flip;
        let sc = if flip { &scene_a } else { &scene_b };
        render_cache::render_scene_cached(&mut cache, &mut canvas, sc, &input);
        canvas.pixels.len()
    });
    let mut hover_idx = 0u32;
    let (cand_hover_p50, cand_hover_p99) = bench_samples(3, 25, || {
        hover_idx = (hover_idx + 1) % 5;
        let hi = CuiFrameInput {
            hovered: HitTarget::Candidate(hover_idx),
            ..input
        };
        render_cache::render_scene_cached(&mut cache, &mut canvas, &scene_a, &hi);
        canvas.pixels.len()
    });
    let (cand_bgra_p50, cand_bgra_p99) = bench_samples(3, 25, || {
        copy_bgra_bytes(&canvas, &mut bgra_out);
        bgra_out.len()
    });

    let voice_model = CuiPanelModel::Voice(VoiceCardModel {
        phase: SiriPhase::VoiceRecording,
        badge: "录音中".into(),
        hints: vec![
            "ctrl+` 上屏".into(),
            "ctrl+1 润色".into(),
            "Esc 取消".into(),
        ],
        blocks: vec![VoiceBlock {
            label: "原文：".into(),
            body: "今天天气不错，我们测试一下独立守护进程的液态玻璃动效性能。".into(),
            max_lines: 4,
            keep_tail: true,
            primary: true,
        }],
        siri_orb: true,
        is_error: false,
    });
    let vscene = compute_layout(&voice_model);
    let mut vcanvas = new_canvas(vscene.logical_w, vscene.logical_h, 2.0);
    let mut vcache = RenderCache::default();
    let mut frame_t = 0.0_f32;
    let (voice_dyn_p50, voice_dyn_p99) = bench_samples(3, 25, || {
        frame_t += 1.0 / 60.0;
        let vi = CuiFrameInput {
            theme: ThemeMode::Dark,
            opacity: 0.92,
            scale: 2.0,
            time_sec: frame_t,
            energy: AudioEnergy {
                rms: 0.55,
                peak: 0.80,
                bands: [0.6, 0.5, 0.4, 0.3],
                voiced: true,
                is_tts: false,
            },
            hovered: HitTarget::None,
            fade_alpha: 1.0,
            siri_palette_override: None,
        };
        render_cache::render_scene_cached(&mut vcache, &mut vcanvas, &vscene, &vi);
        vcanvas.pixels.len()
    });
    let mut vbgra = Vec::new();
    let (voice_bgra_p50, voice_bgra_p99) = bench_samples(3, 25, || {
        copy_bgra_bytes(&vcanvas, &mut vbgra);
        vbgra.len()
    });

    vec![
        (
            format!(
                "CUI cand cold ({}x{}@2x) P50 / P99",
                scene_a.logical_w, scene_a.logical_h
            ),
            format!(
                "{} / {} ms",
                synth::millis(cand_cold_p50),
                synth::millis(cand_cold_p99)
            ),
        ),
        (
            "CUI cand warm-shell page flip P50 / P99".into(),
            format!(
                "{} / {} ms",
                synth::millis(cand_shell_p50),
                synth::millis(cand_shell_p99)
            ),
        ),
        (
            "CUI cand hover/warm P50 / P99".into(),
            format!(
                "{} / {} ms",
                synth::millis(cand_hover_p50),
                synth::millis(cand_hover_p99)
            ),
        ),
        (
            "CUI cand BGRA export P50 / P99".into(),
            format!(
                "{} / {} ms",
                synth::millis(cand_bgra_p50),
                synth::millis(cand_bgra_p99)
            ),
        ),
        (
            format!(
                "CUI voice 60fps dyn ({}x{}@2x) P50 / P99",
                vscene.logical_w, vscene.logical_h
            ),
            format!(
                "{} / {} ms",
                synth::millis(voice_dyn_p50),
                synth::millis(voice_dyn_p99)
            ),
        ),
        (
            "CUI voice BGRA export P50 / P99".into(),
            format!(
                "{} / {} ms",
                synth::millis(voice_bgra_p50),
                synth::millis(voice_bgra_p99)
            ),
        ),
    ]
}
