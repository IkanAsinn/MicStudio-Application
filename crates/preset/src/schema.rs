//! Skema berkas preset (JSON, berversi) dan parser ketat.
//!
//! Aturan parser:
//! - ukuran berkas maksimum [`MAX_PRESET_BYTES`];
//! - field tak dikenal ditolak; field ganda ditolak;
//! - penanda `format` dan `version` wajib dan diperiksa lebih dulu;
//! - semua angka harus finite dan di dalam rentang `dsp_core::params::limits`
//!   (di luar rentang = ditolak, bukan diam-diam dipotong);
//! - berkas hanya berisi data; tidak ada yang dieksekusi atau dimuat.

use dsp_core::params::{self as dp, limits};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const PRESET_FORMAT: &str = "micstudio-preset";
pub const PRESET_VERSION: u32 = 1;
pub const MAX_PRESET_BYTES: usize = 64 * 1024;
pub const MAX_NAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BandType {
    Peak,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
}

impl From<BandType> for dp::BandKind {
    fn from(t: BandType) -> Self {
        match t {
            BandType::Peak => dp::BandKind::Peak,
            BandType::LowShelf => dp::BandKind::LowShelf,
            BandType::HighShelf => dp::BandKind::HighShelf,
            BandType::HighPass => dp::BandKind::HighPass,
            BandType::LowPass => dp::BandKind::LowPass,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Band {
    #[serde(rename = "type")]
    pub kind: BandType,
    pub freq_hz: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default = "default_q")]
    pub q: f32,
}

fn default_q() -> f32 {
    core::f32::consts::FRAC_1_SQRT_2
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct HighPass {
    pub enabled: bool,
    pub freq_hz: f32,
}

impl Default for HighPass {
    fn default() -> Self {
        let d = dp::HighPassParams::default();
        Self {
            enabled: d.enabled,
            freq_hz: d.freq_hz,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Noise {
    pub enabled: bool,
    pub strength: f32,
}

impl Default for Noise {
    fn default() -> Self {
        let d = dp::NoiseParams::default();
        Self {
            enabled: d.enabled,
            strength: d.strength,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Gate {
    pub enabled: bool,
    pub threshold_db: f32,
    pub hysteresis_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub range_db: f32,
}

impl Default for Gate {
    fn default() -> Self {
        let d = dp::GateParams::default();
        Self {
            enabled: d.enabled,
            threshold_db: d.threshold_db,
            hysteresis_db: d.hysteresis_db,
            attack_ms: d.attack_ms,
            hold_ms: d.hold_ms,
            release_ms: d.release_ms,
            range_db: d.range_db,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Compressor {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub knee_db: f32,
    pub makeup_db: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        let d = dp::CompressorParams::default();
        Self {
            enabled: d.enabled,
            threshold_db: d.threshold_db,
            ratio: d.ratio,
            attack_ms: d.attack_ms,
            release_ms: d.release_ms,
            knee_db: d.knee_db,
            makeup_db: d.makeup_db,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limiter {
    pub enabled: bool,
    pub ceiling_db: f32,
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        let d = dp::LimiterParams::default();
        Self {
            enabled: d.enabled,
            ceiling_db: d.ceiling_db,
            release_ms: d.release_ms,
        }
    }
}

/// Isi satu preset (format versi 1). Bagian yang tidak ditulis memakai
/// nilai default (netral).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub format: String,
    pub version: u32,
    pub name: String,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub high_pass: HighPass,
    #[serde(default)]
    pub noise: Noise,
    #[serde(default)]
    pub gate: Gate,
    #[serde(default)]
    pub eq: Vec<Band>,
    #[serde(default)]
    pub compressor: Compressor,
    #[serde(default)]
    pub limiter: Limiter,
}

impl Preset {
    /// Preset netral dengan nama tertentu.
    pub fn neutral(name: &str) -> Self {
        Self {
            format: PRESET_FORMAT.into(),
            version: PRESET_VERSION,
            name: name.into(),
            gain_db: 0.0,
            high_pass: HighPass::default(),
            noise: Noise::default(),
            gate: Gate::default(),
            eq: Vec::new(),
            compressor: Compressor::default(),
            limiter: Limiter::default(),
        }
    }

    /// Periksa semua nilai. Dipanggil oleh parser; juga dipanggil sebelum
    /// menyimpan agar preset tidak sah tidak pernah tertulis.
    pub fn validate(&self) -> Result<()> {
        if self.format != PRESET_FORMAT {
            return Err(Error::WrongFormat(truncate(&self.format)));
        }
        if self.version != PRESET_VERSION {
            return Err(Error::UnsupportedVersion(self.version));
        }
        validate_name(&self.name)?;
        range("gain_db", self.gain_db, limits::GAIN_DB)?;
        range(
            "high_pass.freq_hz",
            self.high_pass.freq_hz,
            limits::HP_FREQ_HZ,
        )?;
        range("noise.strength", self.noise.strength, limits::NS_STRENGTH)?;
        let g = &self.gate;
        range(
            "gate.threshold_db",
            g.threshold_db,
            limits::GATE_THRESHOLD_DB,
        )?;
        range(
            "gate.hysteresis_db",
            g.hysteresis_db,
            limits::GATE_HYSTERESIS_DB,
        )?;
        range("gate.attack_ms", g.attack_ms, limits::GATE_ATTACK_MS)?;
        range("gate.hold_ms", g.hold_ms, limits::GATE_HOLD_MS)?;
        range("gate.release_ms", g.release_ms, limits::GATE_RELEASE_MS)?;
        range("gate.range_db", g.range_db, limits::GATE_RANGE_DB)?;
        if self.eq.len() > dp::MAX_EQ_BANDS {
            return Err(Error::invalid(
                "eq",
                format!("maximum {} bands", dp::MAX_EQ_BANDS),
            ));
        }
        for (i, b) in self.eq.iter().enumerate() {
            range(&format!("eq[{i}].freq_hz"), b.freq_hz, limits::BAND_FREQ_HZ)?;
            range(&format!("eq[{i}].gain_db"), b.gain_db, limits::BAND_GAIN_DB)?;
            range(&format!("eq[{i}].q"), b.q, limits::BAND_Q)?;
        }
        let c = &self.compressor;
        range(
            "compressor.threshold_db",
            c.threshold_db,
            limits::COMP_THRESHOLD_DB,
        )?;
        range("compressor.ratio", c.ratio, limits::COMP_RATIO)?;
        range("compressor.attack_ms", c.attack_ms, limits::COMP_ATTACK_MS)?;
        range(
            "compressor.release_ms",
            c.release_ms,
            limits::COMP_RELEASE_MS,
        )?;
        range("compressor.knee_db", c.knee_db, limits::COMP_KNEE_DB)?;
        range("compressor.makeup_db", c.makeup_db, limits::COMP_MAKEUP_DB)?;
        range(
            "limiter.ceiling_db",
            self.limiter.ceiling_db,
            limits::LIMITER_CEILING_DB,
        )?;
        range(
            "limiter.release_ms",
            self.limiter.release_ms,
            limits::LIMITER_RELEASE_MS,
        )?;
        Ok(())
    }

    /// Ubah ke parameter `dsp-core`. Nilai disanitasi ulang sebagai lapisan
    /// pengaman kedua.
    pub fn to_chain_params(&self) -> dp::ChainParams {
        let mut eq = [dp::BandParams::default(); dp::MAX_EQ_BANDS];
        for (dst, b) in eq.iter_mut().zip(self.eq.iter()) {
            *dst = dp::BandParams {
                kind: b.kind.into(),
                freq_hz: b.freq_hz,
                gain_db: b.gain_db,
                q: b.q,
            };
        }
        let g = &self.gate;
        let c = &self.compressor;
        dp::ChainParams {
            gain_db: self.gain_db,
            high_pass: dp::HighPassParams {
                enabled: self.high_pass.enabled,
                freq_hz: self.high_pass.freq_hz,
            },
            noise: dp::NoiseParams {
                enabled: self.noise.enabled,
                strength: self.noise.strength,
            },
            gate: dp::GateParams {
                enabled: g.enabled,
                threshold_db: g.threshold_db,
                hysteresis_db: g.hysteresis_db,
                attack_ms: g.attack_ms,
                hold_ms: g.hold_ms,
                release_ms: g.release_ms,
                range_db: g.range_db,
            },
            eq,
            compressor: dp::CompressorParams {
                enabled: c.enabled,
                threshold_db: c.threshold_db,
                ratio: c.ratio,
                attack_ms: c.attack_ms,
                release_ms: c.release_ms,
                knee_db: c.knee_db,
                makeup_db: c.makeup_db,
            },
            limiter: dp::LimiterParams {
                enabled: self.limiter.enabled,
                ceiling_db: self.limiter.ceiling_db,
                release_ms: self.limiter.release_ms,
            },
        }
        .sanitized()
    }

    /// Serialisasi ke JSON rapi (untuk ekspor dan penyimpanan).
    pub fn to_json(&self) -> Result<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec_pretty(self).map_err(|e| Error::Syntax(e.to_string()))
    }
}

fn truncate(s: &str) -> String {
    s.chars().take(40).collect()
}

fn range(field: &str, v: f32, (lo, hi): (f32, f32)) -> Result<()> {
    if !v.is_finite() {
        return Err(Error::invalid(field, "not a finite number"));
    }
    if v < lo || v > hi {
        return Err(Error::invalid(
            field,
            format!("{v} outside range {lo}..{hi}"),
        ));
    }
    Ok(())
}

/// Nama: 1-64 karakter, tanpa karakter kontrol, tidak hanya spasi.
pub fn validate_name(name: &str) -> Result<()> {
    let n = name.chars().count();
    if n == 0 || name.trim().is_empty() {
        return Err(Error::invalid("name", "kosong"));
    }
    if n > MAX_NAME_CHARS {
        return Err(Error::invalid(
            "name",
            format!("more than {MAX_NAME_CHARS} characters"),
        ));
    }
    if name.chars().any(|c| c.is_control() || is_bidi_control(c)) {
        return Err(Error::invalid("name", "contains control characters"));
    }
    Ok(())
}

/// Karakter pengubah arah teks bisa dipakai untuk menyamarkan nama.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
}

/// Header minimal untuk memeriksa format dan versi sebelum skema penuh.
#[derive(Deserialize)]
struct Header {
    format: Option<serde_json::Value>,
    version: Option<serde_json::Value>,
}

/// Periksa ukuran, UTF-8, sintaks JSON, penanda format, dan versi. Bila
/// lolos, kembalikan teksnya untuk dideserialisasi langsung ke skema penuh
/// (deserialisasi langsung dari teks juga menolak field ganda).
pub(crate) fn parse_envelope<'a>(
    bytes: &'a [u8],
    format: &str,
    version: u32,
    max: usize,
) -> Result<&'a str> {
    if bytes.len() > max {
        return Err(Error::TooLarge {
            size: bytes.len(),
            max,
        });
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::NotUtf8)?;
    let header: Header = serde_json::from_str(text).map_err(|e| Error::Syntax(e.to_string()))?;
    match header.format {
        Some(serde_json::Value::String(f)) if f == format => {}
        Some(serde_json::Value::String(f)) => return Err(Error::WrongFormat(truncate(&f))),
        _ => return Err(Error::WrongFormat(String::new())),
    }
    match header.version.as_ref().and_then(|v| v.as_u64()) {
        Some(v) if v == version as u64 => {}
        Some(v) => return Err(Error::UnsupportedVersion(v.min(u32::MAX as u64) as u32)),
        None => return Err(Error::invalid("version", "must be an integer")),
    }
    Ok(text)
}

/// Deserialisasi teks yang sudah lolos [`parse_envelope`] ke skema penuh.
pub(crate) fn from_text<T: serde::de::DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| Error::Syntax(e.to_string()))
}

/// Parse dan validasi satu berkas preset. Satu-satunya pintu masuk untuk
/// data preset dari luar (impor, berkas aktif APO, pemulihan cadangan).
pub fn parse_preset(bytes: &[u8]) -> Result<Preset> {
    let text = parse_envelope(bytes, PRESET_FORMAT, PRESET_VERSION, MAX_PRESET_BYTES)?;
    let p: Preset = from_text(text)?;
    p.validate()?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"{
        "format": "micstudio-preset", "version": 1, "name": "Uji",
        "gain_db": 2.0,
        "high_pass": {"enabled": true, "freq_hz": 80},
        "eq": [{"type": "peak", "freq_hz": 3500, "gain_db": 2.5, "q": 1.0},
               {"type": "high_shelf", "freq_hz": 10000, "gain_db": 1.5}]
    }"#;

    #[test]
    fn parses_valid() {
        let p = parse_preset(OK.as_bytes()).unwrap();
        assert_eq!(p.name, "Uji");
        assert_eq!(p.eq.len(), 2);
        assert!((p.eq[1].q - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        let c = p.to_chain_params();
        assert_eq!(c.eq[0].kind, dp::BandKind::Peak);
        assert_eq!(c.eq[2].kind, dp::BandKind::Off);
    }

    #[test]
    fn roundtrip() {
        let p = parse_preset(OK.as_bytes()).unwrap();
        let bytes = p.to_json().unwrap();
        assert_eq!(parse_preset(&bytes).unwrap(), p);
    }

    fn err(s: &str) -> Error {
        parse_preset(s.as_bytes()).unwrap_err()
    }

    #[test]
    fn rejects_unknown_field() {
        let s = OK.replace(
            "\"gain_db\": 2.0",
            "\"gain_db\": 2.0, \"exec\": \"calc.exe\"",
        );
        assert!(matches!(err(&s), Error::Syntax(_)));
        let s = OK.replace("\"q\": 1.0", "\"q\": 1.0, \"x\": 1");
        assert!(matches!(err(&s), Error::Syntax(_)));
    }

    #[test]
    fn rejects_duplicate_field() {
        let s = OK.replace("\"gain_db\": 2.0", "\"gain_db\": 2.0, \"gain_db\": 30.0");
        assert!(matches!(err(&s), Error::Syntax(_)));
        let s = OK.replace("\"version\": 1", "\"version\": 1, \"format\": \"x\"");
        assert!(parse_preset(s.as_bytes()).is_err());
    }

    #[test]
    fn rejects_out_of_range() {
        let s = OK.replace("\"gain_db\": 2.0", "\"gain_db\": 25.0");
        assert!(matches!(err(&s), Error::Invalid { .. }));
        let s = OK.replace("\"freq_hz\": 3500", "\"freq_hz\": 1e300");
        assert!(matches!(err(&s), Error::Invalid { .. }));
        let s = OK.replace("\"q\": 1.0", "\"q\": 0");
        assert!(matches!(err(&s), Error::Invalid { .. }));
    }

    #[test]
    fn rejects_wrong_format_and_version() {
        assert!(matches!(
            err(&OK.replace("micstudio-preset", "lain")),
            Error::WrongFormat(_)
        ));
        assert!(matches!(
            err(&OK.replace("\"version\": 1", "\"version\": 2")),
            Error::UnsupportedVersion(2)
        ));
        assert!(matches!(
            err(&OK.replace("\"version\": 1", "\"version\": \"1\"")),
            Error::Invalid { .. }
        ));
        assert!(matches!(err("[]"), Error::Syntax(_)));
        assert!(matches!(err("{}"), Error::WrongFormat(_)));
    }

    #[test]
    fn rejects_too_many_bands() {
        let band = r#"{"type": "peak", "freq_hz": 1000, "gain_db": 1}"#;
        let bands = [band; 11].join(",");
        let s = format!(r#"{{"format":"micstudio-preset","version":1,"name":"x","eq":[{bands}]}}"#);
        assert!(matches!(err(&s), Error::Invalid { .. }));
    }

    #[test]
    fn rejects_bad_names() {
        for name in ["", "   ", "a\u{0007}b", "a\u{202E}b", &"x".repeat(65)] {
            let s = OK.replace("\"Uji\"", &serde_json::to_string(name).unwrap());
            assert!(matches!(err(&s), Error::Invalid { .. }), "{name:?}");
        }
        let s = OK.replace("\"Uji\"", "\"Suara Siaran ✓\"");
        assert!(parse_preset(s.as_bytes()).is_ok());
    }

    #[test]
    fn rejects_large_and_binary() {
        let big = format!("{}{}", OK, " ".repeat(MAX_PRESET_BYTES));
        assert!(matches!(err(&big), Error::TooLarge { .. }));
        assert!(matches!(
            parse_preset(&[0xff, 0xfe, 0x00]).unwrap_err(),
            Error::NotUtf8
        ));
    }

    #[test]
    fn rejects_deep_nesting() {
        let s = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(parse_preset(s.as_bytes()).is_err());
    }
}
