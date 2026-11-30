//! Sinyal sintetis deterministik untuk uji dan evaluasi.

use std::f32::consts::PI;

pub const SR: u32 = 48_000;

/// Pembangkit acak sederhana (xorshift) agar hasil selalu sama.
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }
    pub fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Segmen bicara/jeda: (mulai, akhir) dalam sampel untuk bagian bicara.
pub fn speech_segments(len: usize) -> Vec<(usize, usize)> {
    let on = (0.45 * SR as f32) as usize;
    let off = (0.30 * SR as f32) as usize;
    let mut v = Vec::new();
    let mut t = off;
    while t + on < len {
        v.push((t, t + on));
        t += on + off;
    }
    v
}

/// "Suara" sintetis: harmonik f0 bervariasi dengan pembentuk formant kasar
/// dan selubung suku kata. Bukan suara manusia; hanya untuk metrik.
pub fn synthetic_voice(len: usize, level_db: f32) -> Vec<f32> {
    let amp = 10f32.powf(level_db / 20.0);
    let mut out = vec![0.0f32; len];
    let formants = [(700.0f32, 1.0f32), (1200.0, 0.6), (2600.0, 0.3)];
    for (k, &(s, e)) in speech_segments(len).iter().enumerate() {
        let f0 = 110.0 + 30.0 * (k % 4) as f32;
        let mut phase = 0.0f32;
        for (i, o) in out[s..e].iter_mut().enumerate() {
            let t = i as f32 / SR as f32;
            let seg = (e - s) as f32 / SR as f32;
            // Selubung naik-turun halus per segmen + 4 Hz suku kata.
            let env = (PI * t / seg).sin() * (0.6 + 0.4 * (2.0 * PI * 4.0 * t).sin().abs());
            let f = f0 * (1.0 + 0.05 * (2.0 * PI * 3.0 * t).sin());
            phase += 2.0 * PI * f / SR as f32;
            let mut v = 0.0;
            for h in 1..=30 {
                let hf = f * h as f32;
                if hf > 8000.0 {
                    break;
                }
                let w: f32 = formants
                    .iter()
                    .map(|&(fc, g)| g / (1.0 + ((hf - fc) / 250.0).powi(2)))
                    .sum();
                v += w * (phase * h as f32).sin() / h as f32;
            }
            *o = v * env;
        }
    }
    normalize_rms_over(&mut out, &speech_segments(len), amp);
    out
}

fn normalize_rms_over(x: &mut [f32], segs: &[(usize, usize)], target_rms: f32) {
    let r = rms_over(x, segs);
    if r > 0.0 {
        let g = target_rms / r;
        x.iter_mut().for_each(|v| *v *= g);
    }
}

/// Noise ruangan: noise putih difilter (kira-kira pink) + dengung kipas.
pub fn room_noise(len: usize, level_db: f32, seed: u32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
    let mut v: Vec<f32> = (0..len)
        .map(|i| {
            let w = rng.next_f32();
            // Filter pink Paul Kellet (versi ekonomis).
            b0 = 0.99765 * b0 + w * 0.0990460;
            b1 = 0.96300 * b1 + w * 0.2965164;
            b2 = 0.57000 * b2 + w * 1.0526913;
            let pink = (b0 + b1 + b2 + w * 0.1848) * 0.2;
            let t = i as f32 / SR as f32;
            let hum = 0.3 * (2.0 * PI * 100.0 * t).sin() + 0.1 * (2.0 * PI * 200.0 * t).sin();
            pink + hum
        })
        .collect();
    let amp = 10f32.powf(level_db / 20.0);
    let r = rms(&v);
    v.iter_mut().for_each(|s| *s *= amp / r);
    v
}

pub fn sine(freq: f32, level_db: f32, len: usize) -> Vec<f32> {
    let a = 10f32.powf(level_db / 20.0);
    (0..len)
        .map(|i| a * (2.0 * PI * freq * i as f32 / SR as f32).sin())
        .collect()
}

pub fn sweep(len: usize, level_db: f32) -> Vec<f32> {
    let a = 10f64.powf(level_db as f64 / 20.0);
    let (f0, f1) = (20.0f64, 20_000.0f64);
    let t_total = len as f64 / SR as f64;
    let k = (f1 / f0).ln();
    (0..len)
        .map(|i| {
            let t = i as f64 / SR as f64;
            let ph =
                2.0 * std::f64::consts::PI * f0 * t_total / k * ((t / t_total * k).exp() - 1.0);
            (a * ph.sin()) as f32
        })
        .collect()
}

pub fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64).sqrt() as f32
}

pub fn rms_over(x: &[f32], segs: &[(usize, usize)]) -> f32 {
    let mut acc = 0.0f64;
    let mut n = 0usize;
    for &(s, e) in segs {
        let e = e.min(x.len());
        if s >= e {
            continue;
        }
        acc += x[s..e]
            .iter()
            .map(|&v| (v as f64) * (v as f64))
            .sum::<f64>();
        n += e - s;
    }
    if n == 0 {
        0.0
    } else {
        (acc / n as f64).sqrt() as f32
    }
}

/// Bagian jeda (kebalikan segmen bicara), dipersempit 50 ms di tiap sisi
/// agar ekor release gate/kompresor tidak ikut terhitung.
pub fn gap_segments(len: usize) -> Vec<(usize, usize)> {
    let margin = (0.05 * SR as f32) as usize;
    let mut v = Vec::new();
    let mut prev_end = 0usize;
    for (s, e) in speech_segments(len) {
        if s > prev_end + 2 * margin {
            v.push((prev_end + margin, s - margin));
        }
        prev_end = e;
    }
    v
}

pub fn db(x: f32) -> f32 {
    if x > 1e-12 {
        20.0 * x.log10()
    } else {
        -240.0
    }
}

/// Magnitudo komponen frekuensi `f` (Goertzel) pada potongan `x`.
pub fn goertzel(x: &[f32], f: f32) -> f32 {
    let w = 2.0 * std::f64::consts::PI * f as f64 / SR as f64;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &v in x {
        let s0 = v as f64 + c * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let p = s1 * s1 + s2 * s2 - c * s1 * s2;
    (p.max(0.0).sqrt() * 2.0 / x.len() as f64) as f32
}
