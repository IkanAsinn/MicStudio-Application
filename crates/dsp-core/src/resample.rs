//! Resampler rasional polifase (D49), dipakai [`crate::adapt::FormatAdapter`]
//! untuk mic yang rate-nya bukan 48 kHz.
//!
//! Rasio `out/in` disederhanakan menjadi `L/M`. Filter prototipe adalah sinc
//! berjendela Kaiser pada rate `L * in`, dipecah menjadi `L` fase. Semua tabel
//! dan riwayat dibuat di [`Resampler::new`]; [`Resampler::process`] tidak
//! mengalokasikan, tidak memakai lock, dan tidak panic.
//!
//! Hanya rate di [`SUPPORTED_RATES`] yang diterima, agar `L` dan ukuran tabel
//! tetap kecil dan terukur.

/// Rate perangkat yang didukung jalur penyesuaian format.
pub const SUPPORTED_RATES: &[u32] = &[
    8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
];

/// Jumlah tap per fase pada rasio 1 (per sisi Nyquist terkecil).
const BASE_TAPS: usize = 48;
/// Batas pita lolos relatif terhadap Nyquist rate terkecil.
const PASSBAND: f64 = 0.90;
/// Parameter jendela Kaiser (redaman stopband sekitar 80 dB).
const KAISER_BETA: f64 = 8.0;

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Fungsi Bessel I0 (deret), hanya saat inisialisasi.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..64 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-12 {
            break;
        }
    }
    sum
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResampleError {
    UnsupportedRate(u32),
}

impl std::fmt::Display for ResampleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedRate(r) => write!(f, "unsupported sample rate {r} Hz"),
        }
    }
}

impl std::error::Error for ResampleError {}

pub struct Resampler {
    /// Faktor naik dan turun (rasio keluaran/masukan = up/down).
    up: usize,
    down: usize,
    taps: usize,
    /// Koefisien per fase: `coefs[p * taps + k]` untuk masukan ke-`k` terakhir.
    coefs: Vec<f32>,
    /// Riwayat masukan, ditulis dua kali (`pos` dan `pos + taps`) agar jendela
    /// `taps` sampel terakhir selalu bersebelahan.
    hist: Vec<f32>,
    pos: usize,
    /// Fase keluaran berikutnya, selalu `< up` di antara sampel masukan.
    phase: usize,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Result<Self, ResampleError> {
        for r in [in_rate, out_rate] {
            if !SUPPORTED_RATES.contains(&r) {
                return Err(ResampleError::UnsupportedRate(r));
            }
        }
        let g = gcd(in_rate, out_rate);
        let up = (out_rate / g) as usize;
        let down = (in_rate / g) as usize;
        // Turun rate: tap ditambah sebanding rasio agar pita transisi tetap
        // sempit relatif terhadap Nyquist keluaran.
        let ratio = (in_rate as f64 / out_rate as f64).max(1.0);
        let taps = ((BASE_TAPS as f64 * ratio).ceil() as usize).max(4);
        let n = taps * up;
        // Cutoff dinormalisasi ke rate `up * in` (siklus/sampel).
        let fc = 0.5 * PASSBAND / (up.max(down) as f64);
        let mid = (n as f64 - 1.0) / 2.0;
        let i0b = bessel_i0(KAISER_BETA);
        let mut proto = vec![0.0f64; n];
        for (j, h) in proto.iter_mut().enumerate() {
            let t = j as f64 - mid;
            let x = 2.0 * fc * t;
            let sinc = if x.abs() < 1e-12 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            let r = t / (mid + 1.0);
            let w = bessel_i0(KAISER_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            // Penguatan `up`: interpolasi menyisipkan nol di antara sampel.
            *h = 2.0 * fc * sinc * w * up as f64;
        }
        let mut coefs = vec![0.0f32; n];
        for p in 0..up {
            // Normalisasi per fase: DC lolos tepat 1 di setiap fase.
            let sum: f64 = (0..taps).map(|k| proto[p + k * up]).sum();
            let norm = if sum.abs() > 1e-12 { 1.0 / sum } else { 0.0 };
            for k in 0..taps {
                coefs[p * taps + k] = (proto[p + k * up] * norm) as f32;
            }
        }
        Ok(Self {
            up,
            down,
            taps,
            coefs,
            hist: vec![0.0; taps * 2],
            pos: 0,
            phase: 0,
        })
    }

    /// Batas atas jumlah keluaran untuk `n` masukan (untuk ukuran buffer).
    pub fn max_output(&self, n: usize) -> usize {
        (n * self.up).div_ceil(self.down) + 1
    }

    /// Tunda kelompok filter dalam sampel keluaran.
    pub fn delay_out(&self) -> f64 {
        (self.taps * self.up - 1) as f64 / (2.0 * self.down as f64)
    }

    pub fn reset(&mut self) {
        self.hist.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
        self.phase = 0;
    }

    /// Ubah `input` dan tulis ke `out`. Mengembalikan jumlah sampel yang
    /// ditulis. Bila `out` penuh, sisa keluaran dibuang (pemanggil memberi
    /// ruang sebesar [`Self::max_output`]).
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) -> usize {
        let taps = self.taps;
        let mut written = 0;
        for &x in input {
            let x = if x.is_finite() { x } else { 0.0 };
            // `pos < taps` selalu; `get_mut` agar tidak mungkin panic.
            if let Some(h) = self.hist.get_mut(self.pos) {
                *h = x;
            }
            if let Some(h) = self.hist.get_mut(self.pos + taps) {
                *h = x;
            }
            // Jendela: sampel terbaru di indeks `pos + taps`, mundur `k`.
            let newest = self.pos + taps;
            while self.phase < self.up {
                let c = self
                    .coefs
                    .get(self.phase * taps..(self.phase + 1) * taps)
                    .unwrap_or(&[]);
                let w = self.hist.get(newest + 1 - taps..=newest).unwrap_or(&[]);
                // c[k] dikalikan masukan ke-k terakhir: w dibaca terbalik.
                let y: f32 = c.iter().zip(w.iter().rev()).map(|(a, b)| a * b).sum();
                if let Some(o) = out.get_mut(written) {
                    *o = y;
                    written += 1;
                }
                self.phase += self.down;
            }
            self.phase -= self.up;
            self.pos = if self.pos + 1 >= taps {
                0
            } else {
                self.pos + 1
            };
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f32, n: usize) -> Vec<f32> {
        (0..n)
            // Fase dihitung f64: f32 pada fase besar menambah derau pita lebar.
            .map(|i| {
                let ph = (i as f64 * freq as f64 / rate as f64).fract();
                (2.0 * std::f64::consts::PI * ph).sin() as f32
            })
            .collect()
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt()
    }

    #[test]
    fn rejects_unknown_rates() {
        assert!(Resampler::new(47_999, 48_000).is_err());
        assert!(Resampler::new(48_000, 0).is_err());
    }

    #[test]
    fn output_count_follows_ratio() {
        for &r in SUPPORTED_RATES {
            let mut d = Resampler::new(r, 48_000).unwrap();
            let x = vec![0.0; r as usize];
            let mut y = vec![0.0; d.max_output(x.len())];
            let n = d.process(&x, &mut y);
            assert_eq!(n, 48_000, "rate {r}");
        }
    }

    #[test]
    fn voice_band_tone_survives_round_trip() {
        for &r in SUPPORTED_RATES {
            let f = 1_000.0;
            let x = sine(r, f, r as usize / 2);
            let mut d = Resampler::new(r, 48_000).unwrap();
            let mut u = Resampler::new(48_000, r).unwrap();
            let mut mid = vec![0.0; d.max_output(x.len())];
            let m = d.process(&x, &mut mid);
            let mut y = vec![0.0; u.max_output(m)];
            let k = u.process(&mid[..m], &mut y).min(x.len());
            // Abaikan awal (tunda filter).
            let skip = k / 4;
            let g = rms(&y[skip..k]) / rms(&x[skip..k]);
            assert!((g - 1.0).abs() < 0.01, "rate {r}: penguatan {g}");
        }
    }

    #[test]
    fn downsampling_rejects_aliases() {
        // 30 kHz di 96 kHz berada di atas Nyquist 48 kHz (24 kHz): harus ditekan.
        let x = sine(96_000, 30_000.0, 48_000);
        let mut d = Resampler::new(96_000, 48_000).unwrap();
        let mut y = vec![0.0; d.max_output(x.len())];
        let n = d.process(&x, &mut y);
        let level = rms(&y[n / 4..n]) / rms(&x);
        assert!(level < 1e-3, "alias {level}");
    }

    #[test]
    fn chunking_does_not_change_output() {
        let x = sine(44_100, 440.0, 4_410);
        let mut a = Resampler::new(44_100, 48_000).unwrap();
        let mut whole = vec![0.0; a.max_output(x.len())];
        let n = a.process(&x, &mut whole);
        let mut b = Resampler::new(44_100, 48_000).unwrap();
        let mut parts = Vec::new();
        let mut buf = vec![0.0; 64];
        for c in x.chunks(7) {
            let k = b.process(c, &mut buf);
            parts.extend_from_slice(&buf[..k]);
        }
        assert_eq!(parts.len(), n);
        assert!(parts.iter().zip(&whole).all(|(p, w)| p == w));
    }

    #[test]
    fn non_finite_input_is_zeroed() {
        let mut d = Resampler::new(44_100, 48_000).unwrap();
        let x = [f32::NAN, f32::INFINITY, 1.0, f32::NEG_INFINITY];
        let mut y = [0.0; 16];
        let n = d.process(&x, &mut y);
        assert!(y[..n].iter().all(|v| v.is_finite()));
    }
}
