//! End-to-end `ior-daemon` CPU, memory, working-set, decoding, and CUI render
//! benchmark invoked via `ior-bench --daemon-perf`.

use std::path::Path;

use engine_core::config::{EngineConfig, FuzzyConfig};
use engine_core::decoder;
use engine_core::segmenter;
use engine_core::session;

use crate::daemon_perf_sub::{
    bench_cui_render, bench_dict_working_set, bench_samples, fmt_bytes_mib, fmt_mib,
    sample_self_mem,
};
use crate::synth;

fn resolve_repo_layers() -> Result<(Vec<&'static Path>, &'static Path), String> {
    let core = Path::new("data/dicts/core.ior");
    let gram = Path::new("data/dicts/core.gram");
    if !core.exists() || !gram.exists() {
        return Err("data/dicts/core.ior and data/dicts/core.gram are required".to_string());
    }
    let mut layers = vec![core];
    for p in [
        "data/dicts/domain-it-ai.ior",
        "data/dicts/domain-office.ior",
        "data/dicts/domain-daily.ior",
    ] {
        let path = Path::new(p);
        if path.exists() {
            layers.push(path);
        }
    }
    Ok((layers, gram))
}

/// Runs the full daemon performance, working-set, and sub-stage benchmark suite.
pub fn run_daemon_perf() -> Result<Vec<(String, String)>, String> {
    let (layer_paths, gram_path) = resolve_repo_layers()?;
    let mem0 = sample_self_mem();

    let cache_dir =
        std::env::temp_dir().join(format!("ior-bench-mmap-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache_dir);
    let owned_layers: Vec<std::path::PathBuf> =
        layer_paths.iter().map(|p| p.to_path_buf()).collect();

    let (dict_cold_secs, dict_cold) = crate::timed(|| {
        ior_engine::mmap_cache::load_or_build_dictionary(&owned_layers, Some(&cache_dir))
    });
    drop(dict_cold?);
    let (gram_cold_secs, lm_cold) =
        crate::timed(|| ior_engine::mmap_cache::load_or_build_lm(gram_path, Some(&cache_dir)));
    drop(lm_cold?);

    let (dict_warm_secs, dict_res) = crate::timed(|| {
        ior_engine::mmap_cache::load_or_build_dictionary(&owned_layers, Some(&cache_dir))
    });
    let dict = dict_res?;
    let (gram_warm_secs, lm_res) =
        crate::timed(|| ior_engine::mmap_cache::load_or_build_lm(gram_path, Some(&cache_dir)));
    let model = lm_res?;
    let dict_img_bytes = dict.image_bytes().len();
    let lm_img_bytes = model.image_bytes().len();
    let mem_loaded = sample_self_mem();

    // First-touch secondary indexes (initials & prefix)
    let (first_init_secs, _) = crate::timed(|| dict.lookup_initials("zh", 32));
    let (first_pref_secs, _) = crate::timed(|| dict.lookup_prefix("s", 50));
    let mem_indexed = sample_self_mem();

    // Realistic 200-key working-set RSS + lookup_top microbenchmark
    let (mem_after_200q, key_p50, key_p99) = bench_dict_working_set(&dict);

    let fuzzy = FuzzyConfig::default();
    let (pref1_p50, pref1_p99) = bench_samples(2, 10, || {
        let a = dict.lookup_prefix("s", 50).len();
        let b = dict.lookup_prefix("j", 50).len();
        let c = dict.lookup_prefix("w", 50).len();
        a + b + c
    });
    let (init2_p50, init2_p99) = bench_samples(2, 15, || {
        let a = dict.lookup_initials("zh", 32).len();
        let b = dict.lookup_initials("jt", 32).len();
        a + b
    });
    let (syl2_p50, syl2_p99) = bench_samples(10, 100, || {
        decoder::candidates_with_lm(&dict, None, Some(&model), &fuzzy, "nihao", 50).len()
    });

    let beam12_input = "jintiantianqibucuowomenquhekafei";
    let (seg12_p50, seg12_p99) = bench_samples(5, 50, || {
        segmenter::top_segmentations(beam12_input, 4).len()
    });
    let (beam12_p50, beam12_p99) = bench_samples(3, 20, || {
        decoder::candidates_with_lm(&dict, None, Some(&model), &fuzzy, beam12_input, 50).len()
    });

    // Simulate realistic typing of an 18-letter Chinese phrase through Session
    // including the per-keystroke refresh + page_count UI queries.
    let mut sess = session::new_session_with(EngineConfig::default(), dict);
    session::set_lm(&mut sess, Some(model));
    let typing_phrase = "jintiantianqibucuo";
    let (type_p50, type_p99) = bench_samples(2, 10, || {
        session::reset(&mut sess);
        let mut total_cands = 0usize;
        for ch in typing_phrase.chars() {
            let _ = session::process_key(&mut sess, ch);
            let _ = session::preedit(&sess);
            total_cands += session::current_page(&sess).len();
            total_cands += session::page_count(&sess);
            total_cands += session::page_count(&sess);
        }
        total_cands
    });
    let per_key_ms = (type_p50 * 1_000.0) / typing_phrase.len() as f64;

    // CUI 2x HiDPI rendering sub-stage microbenchmarks
    let cand_rows = bench_cui_render();
    let _ = std::fs::remove_dir_all(&cache_dir);

    let p50_99_ms = |a: f64, b: f64| format!("{} / {} ms", synth::millis(a), synth::millis(b));
    let mut rows = vec![
        (
            "compiled image sizes (dict / lm)".into(),
            format!(
                "{} / {}",
                fmt_bytes_mib(dict_img_bytes),
                fmt_bytes_mib(lm_img_bytes)
            ),
        ),
        (
            "mem baseline (VmRSS / RssAnon)".into(),
            format!(
                "{} / {}",
                fmt_mib(mem0.vm_rss_kb),
                fmt_mib(mem0.rss_anon_kb)
            ),
        ),
        (
            "mem after dict+lm load".into(),
            format!(
                "{} / {} (RssFile {}, FilePmd {})",
                fmt_mib(mem_loaded.vm_rss_kb),
                fmt_mib(mem_loaded.rss_anon_kb),
                fmt_mib(mem_loaded.rss_file_kb),
                fmt_mib(mem_loaded.file_pmd_kb),
            ),
        ),
        (
            "mem after prefix+initials init".into(),
            format!(
                "{} / {} (RssFile {}, FilePmd {})",
                fmt_mib(mem_indexed.vm_rss_kb),
                fmt_mib(mem_indexed.rss_anon_kb),
                fmt_mib(mem_indexed.rss_file_kb),
                fmt_mib(mem_indexed.file_pmd_kb),
            ),
        ),
        (
            "mem after 200 realistic queries".into(),
            format!(
                "{} / {} (RssFile {}, FilePmd {})",
                fmt_mib(mem_after_200q.vm_rss_kb),
                fmt_mib(mem_after_200q.rss_anon_kb),
                fmt_mib(mem_after_200q.rss_file_kb),
                fmt_mib(mem_after_200q.file_pmd_kb),
            ),
        ),
        (
            "dict layers cold / warm mmap".into(),
            format!(
                "{} ms / {} ms ({} layers)",
                synth::millis(dict_cold_secs),
                synth::millis(dict_warm_secs),
                layer_paths.len()
            ),
        ),
        (
            "gram model cold / warm mmap".into(),
            format!(
                "{} ms / {} ms",
                synth::millis(gram_cold_secs),
                synth::millis(gram_warm_secs)
            ),
        ),
        (
            "dict lookup_top (200 keys) P50 / P99".into(),
            format!("{} / {} us", synth::micros(key_p50), synth::micros(key_p99)),
        ),
        (
            "first lookup_initials(\"zh\")".into(),
            format!("{} ms", synth::millis(first_init_secs)),
        ),
        (
            "first lookup_prefix(\"s\")".into(),
            format!("{} ms", synth::millis(first_pref_secs)),
        ),
        (
            "1-char prefix (s+j+w) P50 / P99".into(),
            p50_99_ms(pref1_p50, pref1_p99),
        ),
        (
            "2-char initials (zh+jt) P50 / P99".into(),
            p50_99_ms(init2_p50, init2_p99),
        ),
        (
            "2-syl \"nihao\" (lim 50) P50 / P99".into(),
            format!(
                "{} / {} us",
                synth::micros(syl2_p50),
                synth::micros(syl2_p99)
            ),
        ),
        (
            "12-syl segmenter only P50 / P99".into(),
            format!(
                "{} / {} us",
                synth::micros(seg12_p50),
                synth::micros(seg12_p99)
            ),
        ),
        (
            "12-syl beam total (lim 50) P50 / P99".into(),
            p50_99_ms(beam12_p50, beam12_p99),
        ),
        (
            "Session 18-key phrase P50 / P99".into(),
            format!("{} ({per_key_ms:.3} ms/key)", p50_99_ms(type_p50, type_p99)),
        ),
    ];
    rows.extend(cand_rows);
    Ok(rows)
}
