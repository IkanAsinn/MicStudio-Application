//! Salinan `nnnoiseless` (third_party, D8) harus memberi keluaran yang sama
//! dengan crate asli 0.5.2: hanya cara FFT dibuat yang berubah.

#![cfg(feature = "rnnoise")]

const FRAME: usize = 480;

/// Sinyal uji: ucapan sintetis kasar (harmonik bergeser) ditambah derau,
/// termasuk bagian hening, dalam skala i16 seperti yang dipakai RNNoise.
fn signal(frames: usize) -> Vec<f32> {
    let mut seed = 0x1234_5678u32;
    (0..frames * FRAME)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = i as f32 / 48_000.0;
            let f0 = 120.0 + 40.0 * (t * 1.3).sin();
            let voiced: f32 = (1..8)
                .map(|h| (2.0 * std::f32::consts::PI * f0 * h as f32 * t).sin() / h as f32)
                .sum();
            let gate = if (i / 24_000) % 3 == 2 { 0.0 } else { 1.0 };
            (voiced * 0.3 * gate + noise * 0.05) * 32_767.0
        })
        .collect()
}

#[test]
fn vendored_matches_upstream() {
    let input = signal(400);
    let mut ours = nnnoiseless::DenoiseState::new();
    let mut theirs = nnnoiseless_upstream::DenoiseState::new();
    let mut a = [0.0f32; FRAME];
    let mut b = [0.0f32; FRAME];
    let mut max_diff = 0.0f32;
    let mut peak = 0.0f32;
    for chunk in input.chunks_exact(FRAME) {
        let va = ours.process_frame(&mut a, chunk);
        let vb = theirs.process_frame(&mut b, chunk);
        assert!((va - vb).abs() < 1e-4, "VAD berbeda: {va} vs {vb}");
        for (x, y) in a.iter().zip(&b) {
            max_diff = max_diff.max((x - y).abs());
            peak = peak.max(y.abs());
        }
    }
    assert!(peak > 1000.0, "sinyal uji terlalu lemah: {peak}");
    // Rencana FFT sama (realfft/rustfft); toleransi kecil hanya untuk
    // urutan operasi floating point.
    assert!(max_diff < 0.5, "selisih maksimum {max_diff} (skala i16)");
}
