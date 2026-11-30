//! Golden test: sinyal sintetis (sweep, noise, impuls) diproses dengan
//! parameter tetap lalu dibandingkan dengan WAV acuan di `tests/golden/`
//! dengan toleransi. Perbarui acuan secara sadar dengan:
//! `UPDATE_GOLDEN=1 cargo test -p dsp-core --test golden`.

#![allow(clippy::field_reassign_with_default)]

use std::path::PathBuf;

use dsp_core::{BandKind, BandParams, ChainParams, NsProfile, Processor};

const SR: u32 = 48_000;
const LEN: usize = 24_000; // 0,5 detik

fn sweep() -> Vec<f32> {
    // Sweep logaritmik 20 Hz -> 20 kHz, -12 dBFS.
    let (f0, f1) = (20.0f64, 20_000.0f64);
    let t_total = LEN as f64 / SR as f64;
    let k = (f1 / f0).ln();
    (0..LEN)
        .map(|i| {
            let t = i as f64 / SR as f64;
            let phase =
                2.0 * std::f64::consts::PI * f0 * t_total / k * ((t / t_total * k).exp() - 1.0);
            (0.25 * phase.sin()) as f32
        })
        .collect()
}

fn noise() -> Vec<f32> {
    let mut seed = 0x1234_5678u32;
    (0..LEN)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.2
        })
        .collect()
}

fn impulses() -> Vec<f32> {
    (0..LEN)
        .map(|i| if i % 4800 == 100 { 0.9 } else { 0.0 })
        .collect()
}

fn voice_params(ns: bool) -> ChainParams {
    let mut p = ChainParams::default();
    p.high_pass.enabled = true;
    p.high_pass.freq_hz = 80.0;
    p.noise.enabled = ns;
    p.gate.enabled = true;
    p.gate.threshold_db = -45.0;
    p.compressor.enabled = true;
    p.compressor.threshold_db = -20.0;
    p.compressor.ratio = 2.0;
    p.eq[0] = BandParams {
        kind: BandKind::Peak,
        freq_hz: 300.0,
        gain_db: -3.0,
        q: 1.2,
    };
    p.eq[1] = BandParams {
        kind: BandKind::Peak,
        freq_hz: 3500.0,
        gain_db: 2.5,
        q: 1.0,
    };
    p.eq[2] = BandParams {
        kind: BandKind::HighShelf,
        freq_hz: 10_000.0,
        gain_db: 1.5,
        q: 0.707,
    };
    p
}

fn render(input: &[f32], params: &ChainParams, profile_ns: bool) -> Vec<f32> {
    let mut p = if profile_ns {
        Processor::new(SR, NsProfile::Hemat).unwrap()
    } else {
        Processor::with_suppressor(SR, None).unwrap()
    };
    p.set_params(params);
    p.set_effects_enabled(true);
    let mut buf = input.to_vec();
    buf.extend(std::iter::repeat_n(0.0, p.latency()));
    for chunk in buf.chunks_mut(480) {
        p.process(chunk);
    }
    buf
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.wav"))
}

fn check(name: &str, out: &[f32], tol: f32) {
    let path = golden_path(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SR,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for &v in out {
            w.write_sample(v).unwrap();
        }
        w.finalize().unwrap();
        return;
    }
    let mut r = hound::WavReader::open(&path).unwrap_or_else(|e| {
        panic!("acuan {path:?} tidak ada ({e}); jalankan dengan UPDATE_GOLDEN=1")
    });
    let golden: Vec<f32> = r.samples::<f32>().map(|s| s.unwrap()).collect();
    assert_eq!(golden.len(), out.len(), "{name}: panjang berbeda");
    let max_err = golden
        .iter()
        .zip(out)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        max_err <= tol,
        "{name}: selisih maks {max_err} > toleransi {tol}"
    );
}

#[test]
fn golden_sweep() {
    check(
        "sweep_voice",
        &render(&sweep(), &voice_params(false), false),
        1e-4,
    );
}

#[test]
fn golden_noise() {
    check(
        "noise_voice",
        &render(&noise(), &voice_params(false), false),
        1e-4,
    );
}

#[test]
fn golden_impulse() {
    check(
        "impulse_voice",
        &render(&impulses(), &voice_params(false), false),
        1e-4,
    );
}

#[test]
fn golden_noise_rnnoise() {
    // RNNoise memakai banyak operasi float; toleransi lebih longgar untuk
    // perbedaan urutan pembulatan antar CPU/kompiler.
    check(
        "noise_rnnoise",
        &render(&noise(), &voice_params(true), true),
        2e-3,
    );
}

#[test]
fn golden_sweep_bypass_is_identity() {
    let input = sweep();
    let mut p = Processor::new(SR, NsProfile::Hemat).unwrap();
    let mut buf = input.clone();
    buf.extend(std::iter::repeat_n(0.0, p.latency()));
    p.process(&mut buf);
    assert_eq!(&buf[p.latency()..], &input[..]);
}
