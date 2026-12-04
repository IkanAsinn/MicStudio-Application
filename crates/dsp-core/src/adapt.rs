//! Penyesuaian format mic ke rantai (D49): mic apa pun dari [`SUPPORTED_RATES`]
//! dan 1 sampai [`MAX_CHANNELS`] kanal diproses rantai mono 48 kHz.
//!
//! Alur per potongan: gabung kanal (rata-rata) -> ubah ke 48 kHz -> rantai ->
//! ubah kembali ke rate perangkat -> salin ke semua kanal. Mono 48 kHz tidak
//! memakai kelas ini (jalur lama, tanpa tunda tambahan).
//!
//! Semua buffer dibuat di [`FormatAdapter::new`]; [`FormatAdapter::process`]
//! tanpa alokasi, tanpa lock, tanpa panic. Keluaran selalu sama panjang
//! dengan masukan; tunda tetap ([`FormatAdapter::latency`]).

use crate::chain::Processor;
use crate::resample::{Resampler, SUPPORTED_RATES};
use crate::SAMPLE_RATE;

/// Jumlah kanal terbanyak yang diterima.
pub const MAX_CHANNELS: usize = 16;
/// Frame perangkat per potongan; panggilan lebih panjang dipecah.
const CHUNK: usize = 1_024;

/// Apakah format perangkat ini bisa diproses rantai.
pub fn format_supported(sample_rate: u32, channels: u32) -> bool {
    SUPPORTED_RATES.contains(&sample_rate) && (1..=MAX_CHANNELS as u32).contains(&channels)
}

/// Antrean mono berbentuk ring, kapasitas tetap.
struct Ring {
    buf: Vec<f32>,
    head: usize,
    len: usize,
    /// Jumlah sampel yang terpaksa diisi nol (seharusnya selalu 0).
    underflows: u64,
}

impl Ring {
    fn push(&mut self, v: &[f32]) {
        let cap = self.buf.len();
        for &x in v {
            if self.len >= cap {
                // Tidak boleh terjadi (kapasitas dihitung di `new`); buang.
                break;
            }
            if let Some(s) = self.buf.get_mut((self.head + self.len) % cap) {
                *s = x;
            }
            self.len += 1;
        }
    }

    fn pop(&mut self) -> f32 {
        if self.len == 0 {
            self.underflows = self.underflows.saturating_add(1);
            return 0.0;
        }
        let v = self.buf.get(self.head).copied().unwrap_or(0.0);
        self.head = (self.head + 1) % self.buf.len().max(1);
        self.len -= 1;
        v
    }
}

pub struct FormatAdapter {
    channels: usize,
    /// `None` bila rate perangkat sudah 48 kHz (hanya penggabungan kanal).
    to_chain: Option<Resampler>,
    from_chain: Option<Resampler>,
    mono: Vec<f32>,
    at_chain: Vec<f32>,
    back: Vec<f32>,
    /// Keluaran mono menunggu disalin ke kanal; diisi `prefill` nol di awal
    /// agar selalu cukup walau jumlah keluaran resampler per potongan
    /// berselisih beberapa sampel.
    out: Ring,
    prefill: usize,
}

impl FormatAdapter {
    /// `None` bila format tidak didukung.
    pub fn new(sample_rate: u32, channels: u32) -> Option<Self> {
        if !format_supported(sample_rate, channels) {
            return None;
        }
        let (to_chain, from_chain) = if sample_rate == SAMPLE_RATE {
            (None, None)
        } else {
            (
                Some(Resampler::new(sample_rate, SAMPLE_RATE).ok()?),
                Some(Resampler::new(SAMPLE_RATE, sample_rate).ok()?),
            )
        };
        let at_cap = to_chain.as_ref().map_or(CHUNK, |r| r.max_output(CHUNK));
        let back_cap = from_chain.as_ref().map_or(at_cap, |r| r.max_output(at_cap));
        let prefill = if to_chain.is_some() {
            2 * sample_rate.div_ceil(SAMPLE_RATE) as usize + 4
        } else {
            0
        };
        let mut a = Self {
            channels: channels as usize,
            to_chain,
            from_chain,
            mono: vec![0.0; CHUNK],
            at_chain: vec![0.0; at_cap],
            back: vec![0.0; back_cap],
            out: Ring {
                buf: vec![0.0; prefill + back_cap + CHUNK + 16],
                head: 0,
                len: 0,
                underflows: 0,
            },
            prefill,
        };
        a.reset();
        Some(a)
    }

    /// Tunda total (frame perangkat): penyesuaian format ditambah tunda
    /// rantai (`chain_latency`, frame 48 kHz).
    pub fn latency(&self, sample_rate: u32, chain_latency: usize) -> usize {
        let to_dev = sample_rate as f64 / SAMPLE_RATE as f64;
        let filters = match (&self.to_chain, &self.from_chain) {
            (Some(a), Some(b)) => a.delay_out() * to_dev + b.delay_out(),
            _ => 0.0,
        };
        (chain_latency as f64 * to_dev + filters).round() as usize + self.prefill
    }

    pub fn underflows(&self) -> u64 {
        self.out.underflows
    }

    pub fn reset(&mut self) {
        if let Some(r) = self.to_chain.as_mut() {
            r.reset();
        }
        if let Some(r) = self.from_chain.as_mut() {
            r.reset();
        }
        self.out.buf.iter_mut().for_each(|v| *v = 0.0);
        self.out.head = 0;
        self.out.len = self.prefill.min(self.out.buf.len());
    }

    /// Proses buffer berselang-seling (`frames * channels`) di tempat.
    pub fn process(&mut self, buf: &mut [f32], chain: &mut Processor) {
        let ch = self.channels.max(1);
        let inv = 1.0 / ch as f32;
        for block in buf.chunks_mut(CHUNK * ch) {
            // 1. Gabung kanal (nilai bukan bilangan dianggap 0).
            let mut frames = 0;
            for (m, f) in self.mono.iter_mut().zip(block.chunks(ch)) {
                let s: f32 = f.iter().map(|&x| if x.is_finite() { x } else { 0.0 }).sum();
                *m = s * inv;
                frames += 1;
            }
            let mono = self.mono.get_mut(..frames).unwrap_or(&mut []);
            // 2-4. Ke 48 kHz, rantai, kembali ke rate perangkat.
            match (self.to_chain.as_mut(), self.from_chain.as_mut()) {
                (Some(down), Some(up)) => {
                    let n = down.process(mono, &mut self.at_chain);
                    let at = self.at_chain.get_mut(..n).unwrap_or(&mut []);
                    chain.process(at);
                    let k = up.process(at, &mut self.back);
                    self.out.push(self.back.get(..k).unwrap_or(&[]));
                }
                _ => {
                    chain.process(mono);
                    self.out.push(mono);
                }
            }
            // 5. Salin ke semua kanal.
            for f in block.chunks_mut(ch) {
                let v = self.out.pop();
                f.iter_mut().for_each(|s| *s = v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChainParams, CompiledParams, NsProfile};

    fn chain(gain_db: f32) -> Processor {
        let mut p = Processor::new(SAMPLE_RATE, NsProfile::Hemat).unwrap();
        let mut c = ChainParams::default();
        c.gain_db = gain_db;
        c.limiter.enabled = false;
        p.apply_compiled(&CompiledParams::compile(&c, SAMPLE_RATE));
        p.set_effects_enabled(true);
        p.reset();
        p
    }

    fn tone(rate: u32, ch: usize, frames: usize) -> Vec<f32> {
        let mut v = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            let s = 0.1 * (2.0 * std::f32::consts::PI * 500.0 * i as f32 / rate as f32).sin();
            v.extend(std::iter::repeat_n(s, ch));
        }
        v
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt()
    }

    #[test]
    fn supported_formats() {
        assert!(format_supported(44_100, 2));
        assert!(format_supported(16_000, 4));
        assert!(format_supported(48_000, 1));
        assert!(!format_supported(44_100, 0));
        assert!(!format_supported(44_100, 17));
        assert!(!format_supported(47_000, 1));
    }

    #[test]
    fn every_format_applies_gain_without_underflow() {
        for &rate in SUPPORTED_RATES {
            for ch in [1u32, 2, 4] {
                if rate == SAMPLE_RATE && ch == 1 {
                    continue;
                }
                let mut a = FormatAdapter::new(rate, ch).unwrap();
                let mut c = chain(6.0);
                let x = tone(rate, ch as usize, rate as usize / 2);
                let mut y = x.clone();
                // Ukuran panggilan berubah-ubah seperti di audiodg.
                let mut off = 0;
                for (i, n) in [rate as usize / 100, 7, 1_500, 333]
                    .iter()
                    .cycle()
                    .enumerate()
                {
                    if off >= y.len() || i > 10_000 {
                        break;
                    }
                    let end = (off + n * ch as usize).min(y.len());
                    a.process(&mut y[off..end], &mut c);
                    off = end;
                }
                assert_eq!(a.underflows(), 0, "{rate} Hz {ch} ch");
                let skip = y.len() / 2;
                let g = rms(&y[skip..]) / rms(&x[skip..]);
                let want = 10f32.powf(6.0 / 20.0);
                assert!((g / want - 1.0).abs() < 0.03, "{rate} Hz {ch} ch: {g}");
                // Semua kanal sama (mono disalin).
                for f in y.chunks(ch as usize) {
                    assert!(f.iter().all(|&s| s == f[0]));
                }
            }
        }
    }

    #[test]
    fn reported_latency_matches_measured_delay() {
        for rate in [16_000u32, 44_100, 96_000] {
            let mut a = FormatAdapter::new(rate, 2).unwrap();
            let mut c = chain(0.0);
            let frames = rate as usize / 5;
            let mut y = vec![0.0; frames * 2];
            y[0] = 1.0;
            y[1] = 1.0;
            a.process(&mut y, &mut c);
            let peak = y
                .chunks(2)
                .enumerate()
                .max_by(|p, q| p.1[0].abs().total_cmp(&q.1[0].abs()))
                .map(|(i, _)| i)
                .unwrap();
            let want = a.latency(rate, c.latency());
            assert!(
                peak.abs_diff(want) <= 2,
                "{rate}: puncak {peak}, dilaporkan {want}"
            );
        }
    }

    #[test]
    fn non_finite_input_never_leaks() {
        let mut a = FormatAdapter::new(44_100, 2).unwrap();
        let mut c = chain(0.0);
        let mut y = vec![f32::NAN; 882];
        y[1] = f32::INFINITY;
        a.process(&mut y, &mut c);
        assert!(y.iter().all(|v| v.is_finite()));
    }
}
