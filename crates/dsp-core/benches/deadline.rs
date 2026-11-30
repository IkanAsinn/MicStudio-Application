//! Benchmark tenggat 10 ms per frame.
//!
//! Hanya mengukur rantai DSP pada satu core, tanpa overhead `audiodg.exe` dan
//! mesin audio Windows. Angka final diukur setelah APO berjalan (Lapisan 2).
//! Jalankan: `cargo bench -p dsp-core --bench deadline`.

#![allow(clippy::field_reassign_with_default)]

use std::hint::black_box;
use std::time::Instant;

use dsp_core::{BandKind, BandParams, ChainParams, NsProfile, Processor};

const SR: u32 = 48_000;
const FRAME: usize = 480;
const FRAMES: usize = 6_000; // 60 detik audio

fn signal() -> Vec<f32> {
    let mut seed = 7u32;
    (0..FRAME * 100)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02;
            let t = i as f32 / SR as f32;
            n + 0.3 * (2.0 * std::f32::consts::PI * 180.0 * t).sin()
        })
        .collect()
}

fn full_params(ns: bool) -> ChainParams {
    let mut p = ChainParams::default();
    p.gain_db = 3.0;
    p.high_pass.enabled = true;
    p.noise.enabled = ns;
    p.noise.strength = 0.8;
    p.gate.enabled = true;
    p.compressor.enabled = true;
    let bands = [
        (BandKind::Peak, 300.0, -3.0, 1.2),
        (BandKind::Peak, 3500.0, 2.5, 1.0),
        (BandKind::HighShelf, 10_000.0, 1.5, 0.707),
        (BandKind::Peak, 7000.0, -2.0, 2.0),
        (BandKind::LowShelf, 120.0, 2.0, 0.707),
    ];
    for (b, &(kind, freq_hz, gain_db, q)) in p.eq.iter_mut().zip(bands.iter()) {
        *b = BandParams {
            kind,
            freq_hz,
            gain_db,
            q,
        };
    }
    p
}

fn run(name: &str, effects: bool, params: ChainParams) {
    let mut proc = Processor::new(SR, NsProfile::Hemat).expect("init");
    proc.set_params(&params);
    proc.set_effects_enabled(effects);
    let sig = signal();
    let mut buf = [0.0f32; FRAME];
    // Pemanasan (juga memicu alokasi lazy di thread ini).
    for k in 0..50 {
        buf.copy_from_slice(&sig[(k % 100) * FRAME..(k % 100 + 1) * FRAME]);
        proc.process(&mut buf);
    }
    let mut times = Vec::with_capacity(FRAMES);
    for k in 0..FRAMES {
        buf.copy_from_slice(&sig[(k % 100) * FRAME..(k % 100 + 1) * FRAME]);
        let t0 = Instant::now();
        proc.process(black_box(&mut buf));
        times.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let p99 = times[times.len() * 99 / 100];
    let max = *times.last().unwrap();
    let deadline_us = 10_000.0;
    println!(
        "{name:<34} rata2 {mean:8.1} us  p99 {p99:8.1} us  maks {max:8.1} us  \
         beban rata2 {:.3}% dari tenggat 10 ms",
        mean / deadline_us * 100.0
    );
    assert!(
        max < deadline_us,
        "{name}: frame terlama melewati tenggat 10 ms"
    );
}

fn main() {
    // `cargo test --benches` memanggil dengan --bench; selalu jalankan.
    println!(
        "Benchmark tenggat 10 ms (OS: {}, {}; hanya rantai DSP, bukan angka final APO)",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    run("efek mati (bypass)", false, full_params(true));
    run("rantai default (netral)", true, ChainParams::default());
    run("rantai penuh tanpa NS", true, full_params(false));
    run("rantai penuh + RNNoise", true, full_params(true));
}
