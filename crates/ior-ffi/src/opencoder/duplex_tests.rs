//! Hermetic end-to-end full-duplex voice tests:
//! 1. Streaming sentence-chunked TTS starts speaking before `opencoder run` exits,
//!    and `Esc` mutes TTS cleanly without dropping `session_id`;
//! 2. Pure delayed speaker echo fed back into the mic triggers zero false VAD/barge-in;
//! 3. Double-talk (near-end human voice over echo) triggers hard barge-in, stops TTS
//!    promptly, and continues on the same persistent session;
//! 4. Concurrent run + TTS barge-in drops leaked self-echo text via `echo_guard` and
//!    forcibly steers on real human supplement with clean `< 2 s` `Ctrl+K` teardown.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use engine_core::dict::Dictionary;
use voice::echo_ref::snapshot_echo_ref;

use super::e2e_tests::{pcm_tone, spawn_stub_asr, wait_until};
use super::tests::{temp_dir, write_exec_script};
use crate::engine_state;
use crate::host_keys;
use crate::host_panel;
use crate::keysym::XK_ESCAPE;
use crate::opencoder::{self, STATE_IDLE, STATE_LISTENING, STATE_RUNNING, STATE_SPEAKING};
use crate::voice as ior_voice;

fn broadband_pcm(sample_rate: u32, duration_ms: u32, seed: u32, amp: f32) -> Vec<u8> {
    let n = (u64::from(sample_rate) * u64::from(duration_ms) / 1_000) as usize;
    let mut out = Vec::with_capacity(n * 2);
    let mut x = seed.wrapping_add(1);
    for i in 0..n {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((x >> 16) as f32 / 32768.0) - 1.0;
        let tone = (i as f32 * 0.19).sin() * 0.6 + (i as f32 * 0.41).cos() * 0.4;
        let s = ((tone * 0.65 + noise * 0.35) * amp).clamp(-32000.0, 32000.0) as i16;
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

fn write_stub_tts_pcm(dir: &Path, duration_ms: u32) -> std::path::PathBuf {
    let pcm_path = dir.join(format!("tts-{duration_ms}.pcm"));
    fs::write(&pcm_path, broadband_pcm(16_000, duration_ms, 77, 11_000.0)).expect("write tts pcm");
    write_exec_script(
        dir,
        &format!("stub-tts-{duration_ms}.sh"),
        &format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", pcm_path.display()),
    )
}

fn hermetic_duplex_engine(
    asr_url: String,
    stub_oc: &Path,
    stub_tts: &Path,
    workdir: &Path,
) -> engine_state::IorEngine {
    let mut cfg = ior_config::Config::default();
    cfg.voice.live = false;
    cfg.voice.capture_command = "auto".to_string();
    cfg.voice.asr.engine = ior_config::AsrEngineMode::Remote;
    cfg.asr.endpoint = asr_url;
    cfg.asr.model = "stub-asr".to_string();
    cfg.asr.timeout_ms = 5_000;
    cfg.llm.enabled = false;
    cfg.tts.enabled = true;
    cfg.tts.engine = ior_config::TtsEngineMode::Custom;
    cfg.tts.fallback = false;
    cfg.tts.sample_rate = 16_000;
    cfg.tts.local_command = stub_tts.to_string_lossy().into_owned();
    cfg.tts.playback_command = "cat".to_string();
    cfg.opencoder.command = stub_oc.to_string_lossy().into_owned();
    cfg.opencoder.workdir = workdir.to_string_lossy().into_owned();
    cfg.opencoder.silence_ms = 400;
    cfg.opencoder.min_speech_ms = 200;
    cfg.opencoder.vad_threshold = 400;
    cfg.opencoder.notify = false;
    cfg.opencoder.duplex = true;
    cfg.opencoder.aec_mode = ior_config::AecMode::Software;
    cfg.opencoder.barge_in = true;
    cfg.opencoder.barge_in_ms = 120;
    cfg.opencoder.barge_in_threshold_boost = 160;
    cfg.opencoder.echo_tail_ms = 160;
    let mut engine = engine_state::new_engine_with_user_config(cfg, Dictionary::builtin(), None);
    ior_voice::set_host_capture(&mut engine.voice, true);
    opencoder::set_host_capture(&mut engine.opencoder, true);
    engine
}

fn push_speech_utterance(engine: &engine_state::IorEngine, seed: u32) {
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &broadband_pcm(16_000, 320, seed, 6_000.0)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
}

#[test]
fn streaming_first_sentence_tts_starts_mid_run_and_esc_mutes_keeping_session() {
    let dir = temp_dir("duplex-stream");
    let stub_tts = write_stub_tts_pcm(&dir, 1_400);
    let stub_oc = write_exec_script(
        &dir,
        "stub-oc-stream.sh",
        "#!/bin/sh\n\
         printf '[session SESS_DUPLEX_1]\\n' >&2\n\
         printf '第一句已经完成了。'\n\
         sleep 0.9\n\
         printf '第二句紧接着播报。\\n'\n",
    );
    let (asr_url, asr_handle) = spawn_stub_asr(vec!["给我汇报一下进度".to_string()]);
    let mut engine = hermetic_duplex_engine(asr_url, &stub_oc, &stub_tts, &dir);

    assert!(opencoder::is_duplex_enabled(&engine.opencoder));
    assert_eq!(
        opencoder::start(&mut engine.opencoder, &engine.voice.settings),
        STATE_LISTENING
    );
    wait_until(&mut engine, |e| {
        opencoder::aec_mode(&e.opencoder) == "software-nlms"
    });

    push_speech_utterance(&engine, 11);

    // Sentence 1 MUST begin TTS playback while `opencoder run` is STILL running!
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == STATE_RUNNING
            && opencoder::is_tts_playing(&e.opencoder)
            && opencoder::tts_text(&e.opencoder).contains("第一句")
    });

    // After opencoder exits, runtime stays in STATE_SPEAKING while TTS finishes.
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == STATE_SPEAKING && opencoder::is_tts_playing(&e.opencoder)
    });
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_DUPLEX_1");

    // Esc mutes TTS cleanly while keeping session open and session_id intact.
    let esc_act = host_keys::handle_key_event(&mut engine, XK_ESCAPE, 0, false, false);
    assert_ne!(esc_act & crate::host_state::ACT_CONSUMED, 0);
    assert!(opencoder::is_session_open(&engine.opencoder));
    assert_eq!(opencoder::phase(&engine.opencoder), STATE_LISTENING);
    assert!(!opencoder::is_tts_playing(&engine.opencoder));
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_DUPLEX_1");

    let _ = opencoder::stop(&mut engine.opencoder);
    asr_handle.join().expect("asr");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pure_speaker_echo_never_triggers_and_double_talk_barges_in_on_same_session() {
    let dir = temp_dir("duplex-barge");
    let stub_tts = write_stub_tts_pcm(&dir, 2_400);
    let log_file = dir.join("barge.log");
    let stub_oc = write_exec_script(
        &dir,
        "stub-oc-barge.sh",
        &format!(
            "#!/bin/sh\n\
             LOG='{}'\n\
             SID=''\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -s) SID=\"$2\"; shift 2 ;;\n\
                 --) shift; break ;;\n\
                 *) shift ;;\n\
               esac\n\
             done\n\
             printf 'SID=%s|PROMPT=%s\\n' \"$SID\" \"$*\" >> \"$LOG\"\n\
             printf '[session %s]\\n' \"${{SID:-SESS_BARGE_1}}\" >&2\n\
             case \"$*\" in\n\
               *详细介绍*)\n\
                 printf '下面为您详细介绍整个系统架构和每个组件的具体工作原理。\\n'\n\
                 ;;\n\
               *)\n\
                 printf '好的。\\n'\n\
                 ;;\n\
             esac\n",
            log_file.display()
        ),
    );
    let (asr_url, asr_handle) = spawn_stub_asr(vec![
        "详细介绍一下".to_string(),
        "改查一下系统负载".to_string(),
    ]);
    let mut engine = hermetic_duplex_engine(asr_url, &stub_oc, &stub_tts, &dir);
    assert_eq!(
        opencoder::start(&mut engine.opencoder, &engine.voice.settings),
        STATE_LISTENING
    );

    // 1. Trigger Turn 1 and wait until TTS is actively speaking.
    push_speech_utterance(&engine, 21);
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == STATE_SPEAKING && opencoder::is_tts_playing(&e.opencoder)
    });

    // 2. Feed pure scaled delayed speaker echo back into mic for 360 ms:
    // MUST trigger ZERO false speaking or barge-in events!
    let echo_ref = opencoder::echo_ref(&engine.opencoder).expect("echo_ref");
    for _ in 0..18 {
        let ref_samples = snapshot_echo_ref(&echo_ref, 960);
        if ref_samples.len() >= 640 {
            let start = ref_samples.len() - 640;
            let mut echo_frame = Vec::with_capacity(640);
            for &s in &ref_samples[start..start + 320] {
                let scaled = (f32::from(s) * 0.55) as i16;
                echo_frame.extend_from_slice(&scaled.to_le_bytes());
            }
            let _ = opencoder::push_pcm(&engine.opencoder, &echo_frame);
        }
        std::thread::sleep(Duration::from_millis(20));
        let _ = host_panel::poll_voice(&mut engine);
    }
    assert_eq!(
        opencoder::barge_in_count(&engine.opencoder),
        0,
        "pure speaker echo must never trigger barge-in"
    );
    assert!(!opencoder::is_speaking(&engine.opencoder));
    assert_eq!(opencoder::turn_count(&engine.opencoder), 1);

    // 3. Inject real double-talk (uncorrelated near-end human voice over speaker echo):
    // MUST barge in promptly, stop TTS, and execute Turn 2 on SAME SESS_BARGE_1!
    let near = broadband_pcm(16_000, 360, 999, 7_500.0);
    let t0 = Instant::now();
    for chunk in near.chunks(640) {
        let _ = opencoder::push_pcm(&engine.opencoder, chunk);
        std::thread::sleep(Duration::from_millis(12));
        let _ = host_panel::poll_voice(&mut engine);
    }
    let _ = opencoder::push_pcm(&engine.opencoder, &pcm_tone(16_000, 500, 10));

    wait_until(&mut engine, |e| {
        opencoder::barge_in_count(&e.opencoder) >= 1
            && opencoder::turn_count(&e.opencoder) == 2
            && opencoder::phase(&e.opencoder) != STATE_RUNNING
    });
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "barge-in turn 2 must complete promptly, took {:?}",
        t0.elapsed()
    );
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_BARGE_1");

    let _ = opencoder::stop(&mut engine.opencoder);
    asr_handle.join().expect("asr");

    let logged = fs::read_to_string(&log_file).expect("read log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 2, "{logged}");
    assert!(lines[1].starts_with("SID=SESS_BARGE_1|"), "{}", lines[1]);
    assert!(lines[1].contains("改查一下系统负载"), "{}", lines[1]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn echo_guard_blocks_leaked_self_echo_and_real_barge_in_steers_running_turn() {
    let dir = temp_dir("duplex-steer");
    let stub_tts = write_stub_tts_pcm(&dir, 2_400);
    let log_file = dir.join("duplex-steer.log");
    let stub_oc = write_exec_script(
        &dir,
        "stub-oc-duplex-steer.sh",
        &format!(
            "#!/bin/sh\n\
             LOG='{}'\n\
             SID=''\n\
             while [ $# -gt 0 ]; do\n\
               case \"$1\" in\n\
                 -s) SID=\"$2\"; shift 2 ;;\n\
                 --) shift; break ;;\n\
                 *) shift ;;\n\
               esac\n\
             done\n\
             printf 'SID=%s|PROMPT=%s\\n' \"$SID\" \"$*\" >> \"$LOG\"\n\
             case \"$*\" in\n\
               *打开火狐*)\n\
                 printf '正在为您打开火狐浏览器。'\n\
                 trap 'printf \"[interrupted]\\n[session SESS_DS_1]\\n\" >&2; exit 0' INT\n\
                 sleep 30 &\n\
                 wait $!\n\
                 ;;\n\
               *)\n\
                 printf '[session %s]\\n' \"${{SID:-SESS_DS_1}}\" >&2\n\
                 printf '已改开终端。\\n'\n\
                 ;;\n\
             esac\n",
            log_file.display()
        ),
    );
    // ASR 1: starts slow turn that also streams TTS;
    // ASR 2: simulated leaked echo matching spoken TTS (must be dropped by echo_guard!);
    // ASR 3: real human barge-in supplement (must interrupt TTS + steer running turn!).
    let (asr_url, asr_handle) = spawn_stub_asr(vec![
        "打开火狐".to_string(),
        "打开火狐浏览器".to_string(),
        "不对改开终端".to_string(),
    ]);
    let mut engine = hermetic_duplex_engine(asr_url, &stub_oc, &stub_tts, &dir);
    assert_eq!(
        opencoder::start(&mut engine.opencoder, &engine.voice.settings),
        STATE_LISTENING
    );

    // 1. Turn 1 starts running AND streaming TTS simultaneously.
    push_speech_utterance(&engine, 31);
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == STATE_RUNNING
            && opencoder::is_tts_playing(&e.opencoder)
            && opencoder::turn_count(&e.opencoder) == 1
    });

    // 2. Simulate an utterance whose ASR text leaks back the AI's own TTS sentence:
    // echo_guard must drop it without steering Turn 1!
    push_speech_utterance(&engine, 32);
    std::thread::sleep(Duration::from_millis(350));
    let _ = host_panel::poll_voice(&mut engine);
    assert_eq!(
        opencoder::turn_count(&engine.opencoder),
        1,
        "leaked self-echo transcript must NOT steer Turn 1"
    );

    // 3. Real human barge-in supplement steers Turn 1 immediately.
    let t0 = Instant::now();
    push_speech_utterance(&engine, 33);
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 2 && opencoder::phase(&e.opencoder) != STATE_RUNNING
    });
    assert!(t0.elapsed() < Duration::from_secs(3));
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_DS_1");

    // 4. Ctrl+K stops capture + exec + TTS cleanly within 2 s.
    let stop_t0 = Instant::now();
    let _ = opencoder::stop(&mut engine.opencoder);
    assert_eq!(opencoder::phase(&engine.opencoder), STATE_IDLE);
    drop(engine);
    assert!(stop_t0.elapsed() < Duration::from_secs(2));

    asr_handle.join().expect("asr");
    let logged = fs::read_to_string(&log_file).expect("read log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 2, "{logged}");
    assert!(lines[1].contains("[补充指令 / Steer]"), "{}", lines[1]);
    assert!(lines[1].contains("不对改开终端"), "{}", lines[1]);
    let _ = fs::remove_dir_all(&dir);
}
