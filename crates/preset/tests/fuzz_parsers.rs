//! Fuzz berbasis properti untuk semua parser di crate ini: masukan acak,
//! mutasi berkas sah, dan masukan raksasa. Syarat: tidak pernah panic,
//! dan apa pun yang diterima selalu lolos validasi rentang.

use preset::{builtin_presets, parse_active, parse_preset, parse_settings, ActiveConfig, Profile};
use proptest::prelude::*;

fn valid_samples() -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = builtin_presets()
        .into_iter()
        .map(|b| b.preset.to_json().unwrap())
        .collect();
    let vb = builtin_presets()[1].preset.clone();
    v.push(
        ActiveConfig::new(vb, true, Profile::Hemat)
            .to_json()
            .unwrap(),
    );
    v.push(preset::AppSettings::default().to_json().unwrap());
    v
}

fn check_all(bytes: &[u8]) {
    if let Ok(p) = parse_preset(bytes) {
        p.validate().unwrap();
        let c = p.to_chain_params();
        assert_eq!(c, c.sanitized());
    }
    if let Ok(a) = parse_active(bytes) {
        a.validate().unwrap();
    }
    if let Ok(s) = parse_settings(bytes) {
        s.validate().unwrap();
    }
    let _ = preset::decide_active(Some(bytes));
}

#[derive(Debug, Clone)]
enum Mutation {
    Flip(usize, u8),
    Insert(usize, Vec<u8>),
    Delete(usize, usize),
    Truncate(usize),
    ReplaceNumber(usize, String),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    let tokens = prop::sample::select(vec![
        "1e999",
        "-1e999",
        "NaN",
        "null",
        "\"\"",
        "[]",
        "{}",
        "true",
        "-0",
        "1e-400",
        "18446744073709551616",
        "\"\\u0000\"",
        "\"\\ud800\"",
        ",",
        ":",
        "\"type\"",
    ]);
    prop_oneof![
        (any::<usize>(), any::<u8>()).prop_map(|(i, b)| Mutation::Flip(i, b)),
        (any::<usize>(), prop::collection::vec(any::<u8>(), 1..16))
            .prop_map(|(i, b)| Mutation::Insert(i, b)),
        (any::<usize>(), 1usize..64).prop_map(|(i, n)| Mutation::Delete(i, n)),
        any::<usize>().prop_map(Mutation::Truncate),
        (any::<usize>(), tokens).prop_map(|(i, t)| Mutation::ReplaceNumber(i, t.to_string())),
    ]
}

fn apply(mut b: Vec<u8>, ms: &[Mutation]) -> Vec<u8> {
    for m in ms {
        if b.is_empty() {
            break;
        }
        let len = b.len();
        match m {
            Mutation::Flip(i, x) => b[i % len] ^= x | 1,
            Mutation::Insert(i, bytes) => {
                let at = i % len;
                b.splice(at..at, bytes.iter().copied());
            }
            Mutation::Delete(i, n) => {
                let at = i % len;
                let end = (at + n).min(len);
                b.drain(at..end);
            }
            Mutation::Truncate(i) => b.truncate(i % len),
            Mutation::ReplaceNumber(i, tok) => {
                // Ganti angka pertama setelah posisi i dengan token aneh.
                let start = i % len;
                if let Some(p) = b[start..].iter().position(|c| c.is_ascii_digit()) {
                    let s = start + p;
                    let e = b[s..]
                        .iter()
                        .position(|c| !(c.is_ascii_digit() || *c == b'.' || *c == b'-'))
                        .map_or(b.len(), |q| s + q);
                    b.splice(s..e, tok.bytes());
                }
            }
        }
    }
    b
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        check_all(&bytes);
    }

    #[test]
    fn mutated_valid_files_never_panic(
        which in 0usize..11,
        ms in prop::collection::vec(mutation(), 1..6),
    ) {
        let samples = valid_samples();
        let b = apply(samples[which % samples.len()].clone(), &ms);
        check_all(&b);
    }
}

#[test]
fn huge_inputs_are_rejected_quickly() {
    let t = std::time::Instant::now();
    let big = vec![b'['; 50 * 1024 * 1024];
    assert!(parse_preset(&big).is_err());
    assert!(parse_active(&big).is_err());
    assert!(parse_settings(&big).is_err());
    let mut long_string = br#"{"format":"micstudio-preset","version":1,"name":""#.to_vec();
    long_string.extend(std::iter::repeat_n(b'a', 60 * 1024));
    long_string.extend(br#""}"#);
    assert!(parse_preset(&long_string).is_err());
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn every_valid_sample_parses() {
    let s = valid_samples();
    for b in &s[..9] {
        parse_preset(b).unwrap();
    }
    parse_active(&s[9]).unwrap();
    parse_settings(&s[10]).unwrap();
}
