use super::*;
use crate::echo_ref::{new_echo_ref, push_echo_ref_pcm, set_echo_active};

fn synth_speech_like(len: usize, seed: u32, amp: f32) -> Vec<i16> {
    let mut out = Vec::with_capacity(len);
    let mut x = seed.wrapping_add(1);
    for i in 0..len {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((x >> 16) as f32 / 32768.0) - 1.0;
        let tone = (i as f32 * 0.17).sin() * 0.6 + (i as f32 * 0.43).cos() * 0.4;
        out.push(((tone * 0.65 + noise * 0.35) * amp).clamp(-32000.0, 32000.0) as i16);
    }
    out
}

fn to_bytes(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[test]
fn passthrough_when_far_end_is_silent() {
    let echo_ref = new_echo_ref(16_000);
    let mut aec = new_aec(AecConfig::default());
    let frame = to_bytes(&synth_speech_like(320, 7, 4_000.0));
    let out = process_frame(&mut aec, &frame, &echo_ref);
    assert!(!out.far_end_active);
    assert_eq!(out.cleaned_pcm, frame);
    assert!(out.near_end_speech_likely);
}

#[test]
fn cancels_delayed_multi_tap_speaker_echo_and_detects_double_talk() {
    let echo_ref = new_echo_ref(16_000);
    set_echo_active(&echo_ref, true);
    let mut aec = new_aec(AecConfig {
        sample_rate: 16_000,
        vad_threshold: 450,
        barge_in_threshold_boost: 160,
        echo_tail_ms: 250,
        hardware_aec: false,
        enabled: true,
    });
    let delay = 640usize; // 40 ms acoustic delay
    let total = delay + 320 * 16;
    let far = synth_speech_like(total, 42, 10_000.0);
    let near = synth_speech_like(total, 999, 6_500.0);
    push_echo_ref_pcm(&echo_ref, &to_bytes(&far[..delay]));

    let mut last_erle_db = 0.0f32;
    for f in 0..10 {
        let end = delay + (f + 1) * 320;
        let start = end - 320;
        push_echo_ref_pcm(&echo_ref, &to_bytes(&far[start..end]));
        let mic: Vec<i16> = (0..320)
            .map(|i| {
                let idx = start + i - delay;
                (f32::from(far[idx]) * 0.55 + f32::from(far[idx.saturating_sub(3)]) * 0.20)
                    .clamp(-32768.0, 32767.0) as i16
            })
            .collect();
        let out = process_frame(&mut aec, &to_bytes(&mic), &echo_ref);
        assert!(
            out.far_end_active && !out.near_end_speech_likely,
            "f={f}: {out:?}"
        );
        last_erle_db =
            20.0 * ((out.mic_rms + 1.0) / (frame_rms_s16le(&out.cleaned_pcm) + 1.0)).log10();
    }
    assert!(
        last_erle_db >= 12.0,
        "expected ERLE >= 12 dB, got {last_erle_db:.1} dB"
    );

    let mut hits = 0;
    for f in 10..15 {
        let end = delay + (f + 1) * 320;
        let start = end - 320;
        push_echo_ref_pcm(&echo_ref, &to_bytes(&far[start..end]));
        let mic: Vec<i16> = (0..320)
            .map(|i| {
                let idx = start + i - delay;
                let echo =
                    f32::from(far[idx]) * 0.55 + f32::from(far[idx.saturating_sub(3)]) * 0.20;
                (echo + f32::from(near[start + i])).clamp(-32768.0, 32767.0) as i16
            })
            .collect();
        let out = process_frame(&mut aec, &to_bytes(&mic), &echo_ref);
        hits += usize::from(out.near_end_speech_likely);
        assert!(frame_rms_s16le(&out.cleaned_pcm) > 1_200.0);
    }
    assert!(
        hits >= 4,
        "expected rapid double-talk detection, hits={hits}/5"
    );
}
