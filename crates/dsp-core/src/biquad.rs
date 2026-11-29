//! Filter biquad (Transposed Direct Form II) dan desain koefisien
//! (RBJ Audio EQ Cookbook).
//!
//! Desain koefisien memakai fungsi trigonometri dan dilakukan di luar jalur
//! audio (saat parameter dikompilasi). Jalur audio hanya memakai
//! [`Biquad::process`] dan interpolasi koefisien.

use crate::params::BandKind;
use crate::util::flush_denormal;
use core::f32::consts::PI;

/// Koefisien yang sudah dinormalisasi (a0 = 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl Coeffs {
    /// Filter identitas (keluaran = masukan).
    pub const IDENTITY: Coeffs = Coeffs {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// Desain koefisien untuk satu band. Frekuensi dibatasi di bawah Nyquist
    /// (maksimum 0,45 x sample rate) dan Q/gain diasumsikan sudah disanitasi.
    /// Hasil yang tidak stabil atau tidak finite diganti identitas.
    pub fn design(kind: BandKind, freq_hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Coeffs {
        if kind == BandKind::Off || !(sample_rate.is_finite() && sample_rate > 0.0) {
            return Coeffs::IDENTITY;
        }
        let f = freq_hz.clamp(10.0, 0.45 * sample_rate);
        let q = q.clamp(0.05, 50.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let (sw, cw) = w0.sin_cos();
        let alpha = sw / (2.0 * q);
        let a = 10f32.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            BandKind::Off => return Coeffs::IDENTITY,
            BandKind::Peak => (
                1.0 + alpha * a,
                -2.0 * cw,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cw,
                1.0 - alpha / a,
            ),
            BandKind::LowShelf => {
                let sa = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + sa),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - sa),
                    (a + 1.0) + (a - 1.0) * cw + sa,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - sa,
                )
            }
            BandKind::HighShelf => {
                let sa = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + sa),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - sa),
                    (a + 1.0) - (a - 1.0) * cw + sa,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - sa,
                )
            }
            BandKind::HighPass => (
                (1.0 + cw) / 2.0,
                -(1.0 + cw),
                (1.0 + cw) / 2.0,
                1.0 + alpha,
                -2.0 * cw,
                1.0 - alpha,
            ),
            BandKind::LowPass => (
                (1.0 - cw) / 2.0,
                1.0 - cw,
                (1.0 - cw) / 2.0,
                1.0 + alpha,
                -2.0 * cw,
                1.0 - alpha,
            ),
        };
        let c = Coeffs {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        };
        if c.is_finite() && c.is_stable() {
            c
        } else {
            Coeffs::IDENTITY
        }
    }

    pub fn is_finite(&self) -> bool {
        self.b0.is_finite()
            && self.b1.is_finite()
            && self.b2.is_finite()
            && self.a1.is_finite()
            && self.a2.is_finite()
    }

    /// Stabil jika kedua pole di dalam lingkaran satuan: |a2| < 1 dan
    /// |a1| < 1 + a2 (segitiga stabilitas). Wilayah ini konveks, jadi
    /// interpolasi linear antara dua filter stabil juga stabil.
    pub fn is_stable(&self) -> bool {
        self.a2.abs() < 1.0 && self.a1.abs() < 1.0 + self.a2
    }

    /// Geser koefisien menuju `target` sebesar fraksi `t` (0..1).
    #[inline]
    pub fn step_toward(&mut self, target: &Coeffs, t: f32) {
        self.b0 += (target.b0 - self.b0) * t;
        self.b1 += (target.b1 - self.b1) * t;
        self.b2 += (target.b2 - self.b2) * t;
        self.a1 += (target.a1 - self.a1) * t;
        self.a2 += (target.a2 - self.a2) * t;
    }

    /// Selisih maksimum antar koefisien.
    #[inline]
    pub fn max_diff(&self, other: &Coeffs) -> f32 {
        (self.b0 - other.b0)
            .abs()
            .max((self.b1 - other.b1).abs())
            .max((self.b2 - other.b2).abs())
            .max((self.a1 - other.a1).abs())
            .max((self.a2 - other.a2).abs())
    }

    /// Respons magnitudo (dB) pada frekuensi `freq_hz`. Dipakai untuk grafik
    /// kurva EQ dan tes; bukan untuk jalur audio.
    pub fn magnitude_db(&self, freq_hz: f32, sample_rate: f32) -> f32 {
        let w = 2.0 * core::f64::consts::PI * freq_hz as f64 / sample_rate as f64;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let (b0, b1, b2) = (self.b0 as f64, self.b1 as f64, self.b2 as f64);
        let (a1, a2) = (self.a1 as f64, self.a2 as f64);
        let nr = b0 + b1 * c1 + b2 * c2;
        let ni = -(b1 * s1 + b2 * s2);
        let dr = 1.0 + a1 * c1 + a2 * c2;
        let di = -(a1 * s1 + a2 * s2);
        let num = nr * nr + ni * ni;
        let den = dr * dr + di * di;
        (10.0 * (num / den.max(1e-30)).log10()) as f32
    }
}

/// State satu biquad.
#[derive(Debug, Clone, Copy, Default)]
pub struct BiquadState {
    z1: f32,
    z2: f32,
}

/// Satu biquad TDF-II dengan koefisien yang bisa digeser mulus.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    pub current: Coeffs,
    pub target: Coeffs,
    state: BiquadState,
}

impl Default for Biquad {
    fn default() -> Self {
        Self {
            current: Coeffs::IDENTITY,
            target: Coeffs::IDENTITY,
            state: BiquadState::default(),
        }
    }
}

impl Biquad {
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let c = &self.current;
        let y = c.b0 * x + self.state.z1;
        self.state.z1 = flush_denormal(c.b1 * x - c.a1 * y + self.state.z2);
        self.state.z2 = flush_denormal(c.b2 * x - c.a2 * y);
        y
    }

    /// Geser koefisien menuju target. Mengembalikan `true` jika sudah sama.
    #[inline]
    pub fn smooth(&mut self, t: f32) -> bool {
        if self.current == self.target {
            return true;
        }
        if self.current.max_diff(&self.target) < 1.0e-5 {
            self.current = self.target;
            return true;
        }
        self.current.step_toward(&self.target, t);
        false
    }

    /// Langsung pakai target tanpa smoothing (dipakai saat init/reset).
    pub fn snap(&mut self) {
        self.current = self.target;
    }

    pub fn is_identity(&self) -> bool {
        self.current == Coeffs::IDENTITY && self.target == Coeffs::IDENTITY
    }

    pub fn reset(&mut self) {
        self.state = BiquadState::default();
    }

    /// State tidak finite berarti filter rusak; reset dan laporkan.
    pub fn check_and_repair(&mut self) -> bool {
        if self.state.z1.is_finite() && self.state.z2.is_finite() && self.current.is_finite() {
            true
        } else {
            self.state = BiquadState::default();
            self.current = self.target;
            if !self.current.is_finite() {
                self.current = Coeffs::IDENTITY;
                self.target = Coeffs::IDENTITY;
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SR: f32 = 48_000.0;

    fn gain_at(c: &Coeffs, f: f32) -> f32 {
        c.magnitude_db(f, SR)
    }

    #[test]
    fn peak_has_gain_at_center() {
        let c = Coeffs::design(BandKind::Peak, 3500.0, 2.5, 1.0, SR);
        assert!((gain_at(&c, 3500.0) - 2.5).abs() < 0.05);
        assert!(gain_at(&c, 100.0).abs() < 0.1);
        assert!(gain_at(&c, 20.0).abs() < 0.05);
    }

    #[test]
    fn peak_zero_gain_is_flat() {
        let c = Coeffs::design(BandKind::Peak, 1000.0, 0.0, 1.0, SR);
        for f in [50.0, 500.0, 1000.0, 5000.0, 15000.0] {
            assert!(gain_at(&c, f).abs() < 1e-3);
        }
    }

    #[test]
    fn shelves() {
        let hs = Coeffs::design(BandKind::HighShelf, 10_000.0, 1.5, 0.707, SR);
        assert!((gain_at(&hs, 20_000.0) - 1.5).abs() < 0.2);
        assert!(gain_at(&hs, 200.0).abs() < 0.05);
        let ls = Coeffs::design(BandKind::LowShelf, 120.0, 2.0, 0.707, SR);
        assert!((gain_at(&ls, 25.0) - 2.0).abs() < 0.2);
        assert!(gain_at(&ls, 5000.0).abs() < 0.05);
    }

    #[test]
    fn highpass_and_lowpass() {
        let hp = Coeffs::design(
            BandKind::HighPass,
            80.0,
            0.0,
            core::f32::consts::FRAC_1_SQRT_2,
            SR,
        );
        assert!((gain_at(&hp, 80.0) + 3.01).abs() < 0.1);
        // 12 dB/oktaf: satu oktaf di bawah cutoff kira-kira -12 dB.
        assert!(gain_at(&hp, 20.0) < -20.0);
        assert!(gain_at(&hp, 1000.0).abs() < 0.1);
        let lp = Coeffs::design(
            BandKind::LowPass,
            3400.0,
            0.0,
            core::f32::consts::FRAC_1_SQRT_2,
            SR,
        );
        assert!((gain_at(&lp, 3400.0) + 3.01).abs() < 0.1);
        assert!(gain_at(&lp, 12_000.0) < -20.0);
    }

    #[test]
    fn design_is_stable_for_extremes() {
        for kind in [
            BandKind::Peak,
            BandKind::LowShelf,
            BandKind::HighShelf,
            BandKind::HighPass,
            BandKind::LowPass,
        ] {
            for &f in &[20.0, 1000.0, 20_000.0, 1e9, -5.0] {
                for &g in &[-24.0, 0.0, 24.0] {
                    for &q in &[0.1, 0.707, 18.0] {
                        for &sr in &[8_000.0, 44_100.0, 48_000.0, 192_000.0] {
                            let c = Coeffs::design(kind, f, g, q, sr);
                            assert!(c.is_finite() && c.is_stable(), "{kind:?} {f} {g} {q} {sr}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn identity_passes_through() {
        let mut b = Biquad::default();
        for x in [0.0, 0.5, -1.0, 0.25] {
            assert_eq!(b.process(x), x);
        }
    }

    #[test]
    fn smoothing_converges() {
        let mut b = Biquad::default();
        b.target = Coeffs::design(BandKind::Peak, 1000.0, 6.0, 1.0, SR);
        let mut n = 0;
        while !b.smooth(0.05) {
            n += 1;
            assert!(b.current.is_stable());
            assert!(n < 10_000);
        }
        assert_eq!(b.current, b.target);
    }

    #[test]
    fn repair_after_nan_state() {
        let mut b = Biquad::default();
        b.target = Coeffs::design(BandKind::Peak, 1000.0, 6.0, 1.0, SR);
        b.snap();
        b.process(f32::NAN);
        assert!(!b.check_and_repair());
        assert!(b.process(0.5).is_finite());
        assert!(b.check_and_repair());
    }
}
