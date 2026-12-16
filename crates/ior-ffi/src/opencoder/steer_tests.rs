//! End-to-end preemptive `steer` tests for mid-run supplementary voice input.

use std::fs;
use std::time::{Duration, Instant};

use crate::host_panel;
use crate::opencoder::{self, STATE_LISTENING};

use super::e2e_tests::{hermetic_oc_engine, pcm_tone, spawn_stub_asr, wait_until};
use super::tests::{temp_dir, write_exec_script};

#[test]
fn mid_run_supplement_forcibly_steers_running_opencoder_with_same_session() {
    let dir = temp_dir("e2e-steer");
    let log_file = dir.join("steer.log");
    let stub_oc = write_exec_script(
        &dir,
        "stub-oc-steer.sh",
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
             PROMPT=$(printf '%s' \"$*\" | tr '\\n' ' ')\n\
             printf 'SID=%s|PROMPT=%s\\n' \"$SID\" \"$PROMPT\" >> \"$LOG\"\n\
             case \"$PROMPT\" in\n\
               *打开火狐*)\n\
                 trap 'printf \"[interrupted]\\n[session SESS_STEER_1]\\n\" >&2; exit 0' INT\n\
                 sleep 30 &\n\
                 wait $!\n\
                 ;;\n\
               *)\n\
                 printf '[session %s]\\n' \"${{SID:-SESS_STEER_1}}\" >&2\n\
                 printf 'STEERED_OK:%s\\n' \"$SID\"\n\
                 ;;\n\
             esac\n",
            log_file.display()
        ),
    );
    // ASR 1: starts slow task. ASR 2: blank noise (must NOT steer!). ASR 3: real supplement!
    let (asr_url, asr_handle) = spawn_stub_asr(vec![
        "打开火狐".to_string(),
        "   ".to_string(),
        "不对改用谷歌浏览器".to_string(),
    ]);
    let mut engine = hermetic_oc_engine(asr_url, &stub_oc, &dir);
    assert_eq!(
        opencoder::start(&mut engine.opencoder, &engine.voice.settings),
        STATE_LISTENING
    );

    // 1. Turn 1 starts running the slow 30s task.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::phase(&e.opencoder) == opencoder::STATE_RUNNING
            && opencoder::turn_count(&e.opencoder) == 1
    });

    // 2. Noise utterance (blank ASR) while running must NOT interrupt Turn 1.
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    std::thread::sleep(Duration::from_millis(250));
    let _ = host_panel::poll_voice(&mut engine);
    assert_eq!(
        opencoder::phase(&engine.opencoder),
        opencoder::STATE_RUNNING
    );
    assert_eq!(opencoder::turn_count(&engine.opencoder), 1);

    // 3. Real supplementary utterance forcibly steers Turn 1 immediately.
    let t0 = Instant::now();
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 300, 3_000)
    ));
    assert!(opencoder::push_pcm(
        &engine.opencoder,
        &pcm_tone(16_000, 500, 10)
    ));
    wait_until(&mut engine, |e| {
        opencoder::turn_count(&e.opencoder) == 2
            && opencoder::phase(&e.opencoder) == STATE_LISTENING
    });
    assert!(
        t0.elapsed() < Duration::from_secs(3),
        "steer must interrupt 30s turn immediately, not queue behind it"
    );
    assert_eq!(opencoder::session_id(&engine.opencoder), "SESS_STEER_1");
    assert_eq!(
        opencoder::output_text(&engine.opencoder),
        "STEERED_OK:SESS_STEER_1"
    );

    let _ = opencoder::stop(&mut engine.opencoder);
    asr_handle.join().expect("stub asr");

    let logged = fs::read_to_string(&log_file).expect("read steer log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(lines.len(), 2, "{logged}");
    assert!(lines[1].starts_with("SID=SESS_STEER_1|"), "{}", lines[1]);
    assert!(
        lines[1].contains("[补充指令 / Steer]") && lines[1].contains("不对改用谷歌浏览器"),
        "{}",
        lines[1]
    );
    let _ = fs::remove_dir_all(&dir);
}
