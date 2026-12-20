use super::*;
use std::time::Instant;

fn synth_sine_pcm(freq_hz: f32, sample_rate: u32, duration_ms: u32, amp: f32) -> Vec<u8> {
    let n = (u64::from(sample_rate) * u64::from(duration_ms) / 1_000) as usize;
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = (i as f32) / (sample_rate as f32);
        let s = (2.0 * std::f32::consts::PI * freq_hz * t).sin() * amp;
        let v = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[test]
fn silence_stays_at_zero_and_unvoiced() {
    let mut meter = new_meter(16_000, false);
    let zeros = vec![0u8; 640];
    let frame = ingest_pcm_bytes(&mut meter, &zeros);
    assert_eq!(frame.rms, 0.0);
    assert_eq!(frame.bands, [0.0; 4]);
    assert!(!frame.voiced);
    assert!(!frame.is_tts);
}

#[test]
fn four_bands_separate_low_mid_high_frequencies() {
    let sr = 16_000;
    let cases = [
        (160.0_f32, 0usize),
        (680.0_f32, 1usize),
        (1_850.0_f32, 2usize),
        (5_200.0_f32, 3usize),
    ];
    for (freq, expected_band) in cases {
        let mut meter = new_meter(sr, false);
        let pcm = synth_sine_pcm(freq, sr, 240, 0.35);
        let mut frame = AudioLevelFrame::default();
        for chunk in pcm.chunks(640) {
            frame = ingest_pcm_bytes(&mut meter, chunk);
        }
        assert!(frame.voiced, "freq={freq}Hz should trigger voiced");
        assert!(frame.rms > 0.3, "freq={freq}Hz rms={}", frame.rms);
        let dominant = frame
            .bands
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .unwrap();
        assert_eq!(
            dominant, expected_band,
            "freq={freq}Hz expected band {expected_band}, got bands={:?}",
            frame.bands
        );
    }
}

#[test]
fn fast_attack_smooth_release_and_odd_chunk_handling() {
    let mut meter = new_meter(16_000, false);
    let tone = synth_sine_pcm(900.0, 16_000, 120, 0.45);
    // Feed deliberately odd-sized chunks to test carry-byte stitching.
    let mut peak_after_speech = 0.0_f32;
    for chunk in tone.chunks(321) {
        let f = ingest_pcm_bytes(&mut meter, chunk);
        peak_after_speech = peak_after_speech.max(f.rms);
    }
    assert!(peak_after_speech > 0.45, "rms={peak_after_speech}");

    // One 20ms silence chunk should decay smoothly (not drop instantly to 0).
    let after_20ms = ingest_pcm_bytes(&mut meter, &vec![0u8; 640]);
    assert!(after_20ms.rms > 0.25 && after_20ms.rms < peak_after_speech);

    // 1.2s of silence converges to zero.
    let mut tail = after_20ms;
    for _ in 0..60 {
        tail = ingest_pcm_bytes(&mut meter, &vec![0u8; 640]);
    }
    assert_eq!(tail.rms, 0.0);
    assert!(!tail.voiced);
}

#[test]
fn pack_and_unpack_roundtrip_within_precision() {
    let src = AudioLevelFrame {
        rms: 0.731,
        peak: 0.912,
        bands: [0.125, 0.487, 0.892, 0.614],
        voiced: true,
        is_tts: true,
    };
    let packed = pack_level_u64(src);
    let dst = unpack_level_u64(packed);
    assert!((dst.rms - src.rms).abs() < 0.001);
    for i in 0..4 {
        assert!((dst.bands[i] - src.bands[i]).abs() < 0.001);
    }
    assert_eq!(dst.voiced, src.voiced);
    assert_eq!(dst.is_tts, src.is_tts);
    assert_eq!(unpack_level_u64(0), AudioLevelFrame::default());
}

#[test]
fn skips_wav_header_without_false_spike() {
    let mut meter = new_meter(16_000, false);
    let mut wav = crate::capture::wav_bytes(&vec![0u8; 1280], 16_000);
    // Feed in 20-byte pieces across the 44-byte header boundary.
    let mut last = AudioLevelFrame::default();
    for piece in wav.chunks(20) {
        last = ingest_pcm_bytes(&mut meter, piece);
    }
    assert_eq!(last.rms, 0.0, "RIFF header must not spike meter");
    wav.clear();
}

#[test]
fn benchmark_20ms_frame_processing_speed() {
    let mut meter = new_meter(16_000, false);
    let frame_pcm = synth_sine_pcm(1_000.0, 16_000, 20, 0.4);
    let iters = 2_000u32;
    let start = Instant::now();
    let mut acc = 0.0_f32;
    for _ in 0..iters {
        acc += ingest_pcm_bytes(&mut meter, &frame_pcm).rms;
    }
    let elapsed_us = start.elapsed().as_secs_f64() * 1e6;
    let per_frame_us = elapsed_us / f64::from(iters);
    eprintln!(
        "audio_level_bench: {iters} frames of 20ms PCM in {:.1} us ({per_frame_us:.2} us/frame, acc={acc:.1})",
        elapsed_us
    );
    assert!(acc > 100.0);
}

#[test]
fn short_raw_pcm_chunk_starting_with_r_byte_is_not_mistaken_for_wav() {
    let mut meter = new_meter(16_000, false);
    // 2-byte PCM chunk `[0x52 ('R'), 0x60]` is a loud raw sample, NOT a RIFF header.
    let f1 = ingest_pcm_bytes(&mut meter, &[b'R', 0x60]);
    assert!(
        f1.rms > 0.0,
        "non-RIFF 2-byte chunk starting with 'R' must not be dropped as WAV header"
    );
}
