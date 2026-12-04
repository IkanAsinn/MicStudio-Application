//! Property test dan uji batas untuk rantai lengkap.

#![allow(clippy::field_reassign_with_default)]

use dsp_core::params::{
    BandKind, BandParams, ChainParams, CompressorParams, GateParams, HighPassParams, LimiterParams,
    NoiseParams, MAX_EQ_BANDS,
};
use dsp_core::{NsProfile, Processor};
use proptest::prelude::*;

fn any_f32() -> impl Strategy<Value = f32> {
    prop_oneof![
        8 => -100.0f32..100.0,
        1 => Just(f32::NAN),
        1 => Just(f32::INFINITY),
        1 => Just(f32::NEG_INFINITY),
        1 => Just(f32::MAX),
        1 => Just(f32::MIN_POSITIVE / 8.0),
        1 => any::<f32>(),
    ]
}

fn any_kind() -> impl Strategy<Value = BandKind> {
    prop_oneof![
        Just(BandKind::Off),
        Just(BandKind::Peak),
        Just(BandKind::LowShelf),
        Just(BandKind::HighShelf),
        Just(BandKind::HighPass),
        Just(BandKind::LowPass),
    ]
}

fn build_params(f: &[f32], on: &[bool], kinds: &[BandKind]) -> ChainParams {
    let mut bands = [BandParams::default(); MAX_EQ_BANDS];
    for (i, b) in bands.iter_mut().enumerate() {
        *b = BandParams {
            kind: kinds[i],
            freq_hz: f[20 + i * 3] * 300.0,
            gain_db: f[21 + i * 3],
            q: f[22 + i * 3],
        };
    }
    ChainParams {
        gain_db: f[0],
        high_pass: HighPassParams {
            enabled: on[0],
            freq_hz: f[1] * 10.0,
        },
        noise: NoiseParams {
            enabled: on[1],
            strength: f[2],
        },
        gate: GateParams {
            enabled: on[2],
            threshold_db: f[3],
            hysteresis_db: f[4],
            attack_ms: f[5],
            hold_ms: f[6] * 10.0,
            release_ms: f[7] * 20.0,
            range_db: f[8],
        },
        eq: bands,
        compressor: CompressorParams {
            enabled: on[3],
            threshold_db: f[9],
            ratio: f[10],
            attack_ms: f[11],
            release_ms: f[12] * 20.0,
            knee_db: f[13],
            makeup_db: f[14],
        },
        limiter: LimiterParams {
            enabled: on[4],
            ceiling_db: f[15],
            release_ms: f[16],
        },
    }
}

fn any_params() -> impl Strategy<Value = ChainParams> {
    (
        prop::collection::vec(any_f32(), 50),
        prop::collection::vec(any::<bool>(), 5),
        prop::collection::vec(any_kind(), MAX_EQ_BANDS),
    )
        .prop_map(|(f, on, k)| build_params(&f, &on, &k))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Parameter dan masukan apa pun: keluaran selalu finite dan |y| <= 1.
    #[test]
    fn output_always_finite_and_bounded(
        params in any_params(),
        input in prop::collection::vec(any_f32(), 0..3000),
        sizes in prop::collection::vec(0usize..1500, 1..8),
        sr in prop::sample::select(vec![8_000u32, 16_000, 44_100, 48_000, 96_000, 192_000]),
        effects in any::<bool>(),
    ) {
        let mut p = Processor::new(sr, NsProfile::Hemat).unwrap();
        p.set_params(&params);
        p.set_effects_enabled(effects);
        let mut buf = input.clone();
        let mut pos = 0;
        for k in 0.. {
            if pos >= buf.len() || k > 10_000 {
                break;
            }
            let n = sizes[k % sizes.len()].min(buf.len() - pos);
            p.process(&mut buf[pos..pos + n]);
            pos += n;
        }
        // Bila semua ukuran 0, sisa buffer belum diproses: proses sekaligus.
        if pos < buf.len() {
            p.process(&mut buf[pos..]);
        }
        // Dorong sinyal sampai keluar FIFO.
        let mut tail = vec![0.25f32; p.latency() + 10];
        p.process(&mut tail);
        for v in buf.iter().chain(tail.iter()) {
            prop_assert!(v.is_finite());
            if effects {
                prop_assert!(v.abs() <= 1.0 + 1e-6, "keluaran {v}");
            } else {
                // Suara asli: hanya sanitasi (|x| <= 4).
                prop_assert!(v.abs() <= 4.0);
            }
        }
    }

    /// Sanitasi idempoten dan selalu menghasilkan nilai di dalam rentang.
    #[test]
    fn sanitize_is_idempotent(params in any_params()) {
        let s = params.sanitized();
        prop_assert_eq!(s, s.sanitized());
        prop_assert!(s.gain_db.is_finite());
        for b in s.eq.iter() {
            prop_assert!(b.freq_hz.is_finite() && b.gain_db.is_finite() && b.q.is_finite());
        }
    }
}

#[test]
fn all_sample_rates_run_without_ns_except_48k() {
    for sr in [
        8_000u32, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000,
    ] {
        let p = Processor::new(sr, NsProfile::Hemat).unwrap();
        assert_eq!(p.frame_size(), (sr / 100) as usize);
        if sr == 48_000 {
            assert_eq!(p.suppressor_name(), Some("rnnoise"));
        } else {
            assert_eq!(p.suppressor_name(), None, "{sr}");
        }
    }
}

#[test]
fn kualitas_profile_falls_back_to_hemat() {
    let p = Processor::new(48_000, NsProfile::Kualitas).unwrap();
    assert_eq!(p.suppressor_name(), Some("rnnoise"));
}

#[test]
fn extreme_values_hold() {
    let mut p = Processor::new(48_000, NsProfile::Hemat).unwrap();
    let mut params = ChainParams::default();
    params.gain_db = 1e9;
    params.compressor.enabled = true;
    params.compressor.makeup_db = 1e9;
    for b in params.eq.iter_mut() {
        *b = BandParams {
            kind: BandKind::Peak,
            freq_hz: 1000.0,
            gain_db: 1e9,
            q: 1e-9,
        };
    }
    p.set_params(&params);
    p.set_effects_enabled(true);
    let mut buf: Vec<f32> = (0..48_000)
        .map(|i| if i % 2 == 0 { 4.0 } else { -4.0 })
        .collect();
    p.process(&mut buf);
    assert!(buf.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
}

#[test]
fn denormal_input_stays_fast_and_finite() {
    let mut p = Processor::new(48_000, NsProfile::Hemat).unwrap();
    let mut params = ChainParams::default();
    params.eq[0] = BandParams {
        kind: BandKind::LowShelf,
        freq_hz: 100.0,
        gain_db: 6.0,
        q: 0.7,
    };
    params.high_pass.enabled = true;
    p.set_params(&params);
    p.set_effects_enabled(true);
    let mut buf = vec![f32::MIN_POSITIVE / 3.0; 48_000];
    p.process(&mut buf);
    assert!(buf.iter().all(|v| v.is_finite()));
    assert_eq!(p.meter_snapshot().faults, 0);
}
