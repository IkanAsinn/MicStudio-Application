//! Parameter rantai DSP dalam satuan manusia (dB, Hz, ms).
//!
//! Struktur ini `Copy` dan berukuran tetap supaya bisa dikirim ke thread audio
//! tanpa alokasi. Semua nilai dibatasi rentangnya oleh [`ChainParams::sanitized`];
//! jalur audio tidak pernah memakai nilai yang belum disanitasi.

use crate::util::clamp_or;

/// Jumlah maksimum band EQ (di luar high-pass rantai).
pub const MAX_EQ_BANDS: usize = 10;

/// Rentang nilai yang diizinkan. Parser preset memakai konstanta yang sama
/// sehingga APO dan aplikasi selalu sepakat.
pub mod limits {
    pub const GAIN_DB: (f32, f32) = (-24.0, 24.0);
    pub const HP_FREQ_HZ: (f32, f32) = (20.0, 500.0);
    pub const BAND_FREQ_HZ: (f32, f32) = (20.0, 20_000.0);
    pub const BAND_GAIN_DB: (f32, f32) = (-24.0, 24.0);
    pub const BAND_Q: (f32, f32) = (0.1, 18.0);
    pub const NS_STRENGTH: (f32, f32) = (0.0, 1.0);
    pub const GATE_THRESHOLD_DB: (f32, f32) = (-90.0, 0.0);
    pub const GATE_HYSTERESIS_DB: (f32, f32) = (0.0, 12.0);
    pub const GATE_ATTACK_MS: (f32, f32) = (0.1, 50.0);
    pub const GATE_HOLD_MS: (f32, f32) = (0.0, 500.0);
    pub const GATE_RELEASE_MS: (f32, f32) = (5.0, 2000.0);
    pub const GATE_RANGE_DB: (f32, f32) = (-90.0, 0.0);
    pub const COMP_THRESHOLD_DB: (f32, f32) = (-60.0, 0.0);
    pub const COMP_RATIO: (f32, f32) = (1.0, 20.0);
    pub const COMP_ATTACK_MS: (f32, f32) = (0.1, 200.0);
    pub const COMP_RELEASE_MS: (f32, f32) = (5.0, 2000.0);
    pub const COMP_KNEE_DB: (f32, f32) = (0.0, 24.0);
    pub const COMP_MAKEUP_DB: (f32, f32) = (0.0, 24.0);
    pub const LIMITER_CEILING_DB: (f32, f32) = (-12.0, 0.0);
    pub const LIMITER_RELEASE_MS: (f32, f32) = (1.0, 1000.0);
}

/// Jenis filter band EQ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BandKind {
    /// Band kosong (tidak memproses).
    #[default]
    Off,
    Peak,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandParams {
    pub kind: BandKind,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}

impl Default for BandParams {
    fn default() -> Self {
        Self {
            kind: BandKind::Off,
            freq_hz: 1000.0,
            gain_db: 0.0,
            q: 0.707,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HighPassParams {
    pub enabled: bool,
    pub freq_hz: f32,
}

impl Default for HighPassParams {
    fn default() -> Self {
        Self {
            enabled: false,
            freq_hz: 80.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseParams {
    pub enabled: bool,
    /// 0 = suara asli, 1 = hasil noise suppression penuh.
    pub strength: f32,
}

impl Default for NoiseParams {
    fn default() -> Self {
        Self {
            enabled: false,
            strength: 0.8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateParams {
    pub enabled: bool,
    pub threshold_db: f32,
    pub hysteresis_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    /// Redaman saat gate tertutup (misalnya -80 dB).
    pub range_db: f32,
}

impl Default for GateParams {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -50.0,
            hysteresis_db: 4.0,
            attack_ms: 2.0,
            hold_ms: 80.0,
            release_ms: 150.0,
            range_db: -80.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorParams {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
}

impl Default for CompressorParams {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold_db: -18.0,
            ratio: 2.0,
            attack_ms: 10.0,
            release_ms: 120.0,
            knee_db: 6.0,
            makeup_db: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimiterParams {
    pub enabled: bool,
    pub ceiling_db: f32,
    pub release_ms: f32,
}

impl Default for LimiterParams {
    fn default() -> Self {
        Self {
            enabled: true,
            ceiling_db: -1.0,
            release_ms: 50.0,
        }
    }
}

/// Seluruh parameter rantai. Default = semua blok netral kecuali limiter
/// pengaman (-1 dBFS), sehingga hasilnya praktis sama dengan suara asli.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ChainParams {
    pub gain_db: f32,
    pub high_pass: HighPassParams,
    pub noise: NoiseParams,
    pub gate: GateParams,
    pub eq: [BandParams; MAX_EQ_BANDS],
    pub compressor: CompressorParams,
    pub limiter: LimiterParams,
}

fn c(x: f32, r: (f32, f32), fallback: f32) -> f32 {
    clamp_or(x, r.0, r.1, fallback)
}

impl ChainParams {
    /// Salinan dengan semua nilai dibatasi ke rentang sah dan NaN diganti
    /// nilai default. Fungsi ini total: tidak pernah gagal.
    pub fn sanitized(&self) -> ChainParams {
        use limits::*;
        let d = ChainParams::default();
        let mut out = *self;
        out.gain_db = c(self.gain_db, GAIN_DB, 0.0);
        out.high_pass.freq_hz = c(self.high_pass.freq_hz, HP_FREQ_HZ, d.high_pass.freq_hz);
        out.noise.strength = c(self.noise.strength, NS_STRENGTH, d.noise.strength);

        let g = &self.gate;
        let dg = d.gate;
        out.gate.threshold_db = c(g.threshold_db, GATE_THRESHOLD_DB, dg.threshold_db);
        out.gate.hysteresis_db = c(g.hysteresis_db, GATE_HYSTERESIS_DB, dg.hysteresis_db);
        out.gate.attack_ms = c(g.attack_ms, GATE_ATTACK_MS, dg.attack_ms);
        out.gate.hold_ms = c(g.hold_ms, GATE_HOLD_MS, dg.hold_ms);
        out.gate.release_ms = c(g.release_ms, GATE_RELEASE_MS, dg.release_ms);
        out.gate.range_db = c(g.range_db, GATE_RANGE_DB, dg.range_db);

        for (o, b) in out.eq.iter_mut().zip(self.eq.iter()) {
            o.freq_hz = c(b.freq_hz, BAND_FREQ_HZ, 1000.0);
            o.gain_db = c(b.gain_db, BAND_GAIN_DB, 0.0);
            o.q = c(b.q, BAND_Q, 0.707);
        }

        let k = &self.compressor;
        let dk = d.compressor;
        out.compressor.threshold_db = c(k.threshold_db, COMP_THRESHOLD_DB, dk.threshold_db);
        out.compressor.ratio = c(k.ratio, COMP_RATIO, dk.ratio);
        out.compressor.attack_ms = c(k.attack_ms, COMP_ATTACK_MS, dk.attack_ms);
        out.compressor.release_ms = c(k.release_ms, COMP_RELEASE_MS, dk.release_ms);
        out.compressor.knee_db = c(k.knee_db, COMP_KNEE_DB, dk.knee_db);
        out.compressor.makeup_db = c(k.makeup_db, COMP_MAKEUP_DB, dk.makeup_db);

        out.limiter.ceiling_db = c(self.limiter.ceiling_db, LIMITER_CEILING_DB, -1.0);
        out.limiter.release_ms = c(self.limiter.release_ms, LIMITER_RELEASE_MS, 50.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_replaces_nan_and_clamps() {
        let mut p = ChainParams::default();
        p.gain_db = f32::NAN;
        p.gate.threshold_db = 50.0;
        p.eq[0].q = 0.0;
        p.eq[1].freq_hz = f32::INFINITY;
        p.compressor.ratio = -5.0;
        let s = p.sanitized();
        assert_eq!(s.gain_db, 0.0);
        assert_eq!(s.gate.threshold_db, 0.0);
        assert_eq!(s.eq[0].q, 0.1);
        assert_eq!(s.eq[1].freq_hz, 20_000.0);
        assert_eq!(s.compressor.ratio, 1.0);
    }

    #[test]
    fn default_is_neutral() {
        let p = ChainParams::default();
        assert_eq!(p.gain_db, 0.0);
        assert!(!p.high_pass.enabled && !p.noise.enabled && !p.gate.enabled);
        assert!(!p.compressor.enabled);
        assert!(p.eq.iter().all(|b| b.kind == BandKind::Off));
        assert!(p.limiter.enabled);
        assert_eq!(p, p.sanitized());
    }
}
