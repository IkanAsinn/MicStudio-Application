//! Model tampilan portabel (tanpa Slint, diuji di Linux): geometri kurva EQ,
//! teks kartu band, dan format angka (titik desimal, teks UI berbahasa Inggris).
//!
//! Kurva dihitung dari koefisien biquad yang sama dengan `dsp-core`
//! ([`dsp_core::biquad::Coeffs`]), jadi grafik menggambarkan apa yang
//! benar-benar diproses: blok high-pass rantai ditambah semua band EQ.

use dsp_core::biquad::Coeffs;
use dsp_core::params::BandKind;
use preset::schema::{BandType, Preset};

/// Sample rate rantai (Cloud III, 48 kHz).
const SAMPLE_RATE: f32 = dsp_core::SAMPLE_RATE as f32;
/// Rentang frekuensi grafik (Hz).
pub const F_MIN: f32 = 20.0;
pub const F_MAX: f32 = 20_000.0;
/// Rentang dB grafik; kurva di luar rentang dipotong di tepi.
pub const DB_RANGE: f32 = 12.0;

/// Ukuran area grafik dalam piksel logis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plot {
    pub width: f32,
    pub height: f32,
}

impl Plot {
    /// Posisi x untuk frekuensi (skala log).
    pub fn x(&self, freq_hz: f32) -> f32 {
        let f = freq_hz.clamp(F_MIN, F_MAX);
        (f / F_MIN).ln() / (F_MAX / F_MIN).ln() * self.width
    }

    /// Posisi y untuk dB (0 dB di tengah, +DB_RANGE di atas).
    pub fn y(&self, db: f32) -> f32 {
        let d = if db.is_finite() { db } else { 0.0 };
        let d = d.clamp(-DB_RANGE, DB_RANGE);
        (1.0 - (d + DB_RANGE) / (2.0 * DB_RANGE)) * self.height
    }

    fn freq_at(&self, i: usize, n: usize) -> f32 {
        let t = i as f32 / (n - 1) as f32;
        F_MIN * (F_MAX / F_MIN).powf(t)
    }
}

/// Satu filter dalam kurva: indeks kartu (0 = high-pass rantai bila aktif).
fn filters(p: &Preset) -> Vec<Coeffs> {
    let mut v = Vec::with_capacity(p.eq.len() + 1);
    if p.high_pass.enabled {
        v.push(Coeffs::design(
            BandKind::HighPass,
            p.high_pass.freq_hz,
            0.0,
            core::f32::consts::FRAC_1_SQRT_2,
            SAMPLE_RATE,
        ));
    }
    for b in &p.eq {
        v.push(Coeffs::design(
            b.kind.into(),
            b.freq_hz,
            b.gain_db,
            b.q,
            SAMPLE_RATE,
        ));
    }
    v
}

/// Respons total (dB) pada frekuensi `f`.
pub fn response_db(p: &Preset, f: f32) -> f32 {
    filters(p)
        .iter()
        .map(|c| c.magnitude_db(f, SAMPLE_RATE))
        .sum()
}

/// Titik kontrol yang digambar di atas kurva (satu per band EQ; high-pass
/// tidak diberi titik karena digeser lewat kartunya).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Node {
    pub x: f32,
    pub y: f32,
    /// Indeks di `preset.eq`.
    pub band: usize,
}

/// Geometri kurva: perintah path SVG (untuk `Path.commands` Slint) dan titik.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub commands: String,
    pub nodes: Vec<Node>,
}

/// Hitung kurva dengan `points` sampel (minimal 2).
pub fn eq_curve(p: &Preset, plot: Plot, points: usize) -> Curve {
    let n = points.max(2);
    let fs = filters(p);
    let mut commands = String::with_capacity(n * 16);
    for i in 0..n {
        let f = plot.freq_at(i, n);
        let db: f32 = fs.iter().map(|c| c.magnitude_db(f, SAMPLE_RATE)).sum();
        let (x, y) = (plot.x(f), plot.y(db));
        let op = if i == 0 { 'M' } else { 'L' };
        commands.push_str(&format!("{op} {x:.1} {y:.1} "));
    }
    let nodes =
        p.eq.iter()
            .enumerate()
            .map(|(band, b)| Node {
                x: plot.x(b.freq_hz),
                y: plot.y(response_db(p, b.freq_hz)),
                band,
            })
            .collect();
    Curve {
        commands: commands.trim_end().to_string(),
        nodes,
    }
}

/// Angka dengan titik desimal (teks UI berbahasa Inggris), `decimals` digit.
pub fn num(v: f32, decimals: usize) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    format!("{v:.decimals$}")
}

/// Angka dengan tanda (`+2,5`, `-3,0`, `0,0`).
pub fn signed(v: f32, decimals: usize) -> String {
    let s = num(v, decimals);
    if v > 0.0 && !s.starts_with('-') {
        format!("+{s}")
    } else if s
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        num(0.0, decimals)
    } else {
        s
    }
}

/// Frekuensi: `80 Hz`, `3,5 kHz`, `10 kHz`.
pub fn freq(hz: f32) -> String {
    if hz >= 1000.0 {
        let k = hz / 1000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{} kHz", k.round() as i64)
        } else {
            format!("{} kHz", num(k, 1))
        }
    } else {
        format!("{} Hz", hz.round() as i64)
    }
}

/// Isi satu kartu band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BandCard {
    pub title: String,
    pub kind: String,
    pub freq: String,
    pub detail: String,
    /// Indeks di `preset.eq`, atau `None` untuk high-pass rantai.
    pub band: Option<usize>,
}

fn kind_label(t: BandType) -> &'static str {
    match t {
        BandType::Peak => "Peak",
        BandType::LowShelf => "Low shelf",
        BandType::HighShelf => "High shelf",
        BandType::HighPass => "High-pass",
        BandType::LowPass => "Low-pass",
    }
}

/// Kartu band: high-pass rantai (bila aktif) lalu band EQ sesuai urutan.
pub fn band_cards(p: &Preset) -> Vec<BandCard> {
    let mut v = Vec::with_capacity(p.eq.len() + 1);
    if p.high_pass.enabled {
        v.push(BandCard {
            title: String::new(),
            kind: "High-pass".into(),
            freq: freq(p.high_pass.freq_hz),
            detail: "12 dB/oct".into(),
            band: None,
        });
    }
    for (i, b) in p.eq.iter().enumerate() {
        let detail = match b.kind {
            BandType::Peak => format!("{} dB, Q {}", signed(b.gain_db, 1), num(b.q, 1)),
            BandType::LowShelf | BandType::HighShelf => format!("{} dB", signed(b.gain_db, 1)),
            BandType::HighPass | BandType::LowPass => format!("Q {}", num(b.q, 1)),
        };
        v.push(BandCard {
            title: String::new(),
            kind: kind_label(b.kind).into(),
            freq: freq(b.freq_hz),
            detail,
            band: Some(i),
        });
    }
    for (i, c) in v.iter_mut().enumerate() {
        c.title = format!("Band {}", i + 1);
    }
    v
}

/// Label garis frekuensi di bawah grafik (posisi x dan teks).
pub fn freq_ticks(plot: Plot) -> Vec<(f32, String)> {
    [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0]
        .into_iter()
        .map(|f| {
            let label = if f >= 1000.0 {
                format!("{}k", (f / 1000.0) as i64)
            } else {
                format!("{}", f as i64)
            };
            (plot.x(f), label)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use preset::builtin::builtin;

    const PLOT: Plot = Plot {
        width: 620.0,
        height: 240.0,
    };

    #[test]
    fn flat_preset_is_a_flat_line_at_zero() {
        let p = builtin("flat").unwrap().preset;
        for f in [30.0, 300.0, 3000.0, 15000.0] {
            assert!(response_db(&p, f).abs() < 0.05, "{f} Hz");
        }
        let c = eq_curve(&p, PLOT, 64);
        assert!(c.commands.starts_with("M 0.0 120.0"));
        assert!(c.nodes.is_empty());
    }

    #[test]
    fn voice_boost_curve_matches_plan_shape() {
        // PLAN: HP 80 Hz, -3 dB di 300 Hz, +2,5 dB di 3,5 kHz, shelf +1,5 dB di 10 kHz.
        let p = builtin("voice-boost").unwrap().preset;
        assert!(response_db(&p, 30.0) < -6.0, "bass dipotong");
        assert!((response_db(&p, 300.0) + 3.0).abs() < 0.6);
        assert!((response_db(&p, 3500.0) - 2.5).abs() < 0.6);
        let c = eq_curve(&p, PLOT, 128);
        assert_eq!(c.nodes.len(), p.eq.len());
        assert_eq!(c.commands.matches('L').count(), 127);
    }

    #[test]
    fn plot_mapping_and_clamping() {
        assert_eq!(PLOT.x(F_MIN), 0.0);
        assert!((PLOT.x(F_MAX) - PLOT.width).abs() < 1e-3);
        assert!(
            (PLOT.x(5.0) - 0.0).abs() < 1e-6,
            "di bawah rentang dipotong"
        );
        assert_eq!(PLOT.y(0.0), 120.0);
        assert_eq!(PLOT.y(DB_RANGE), 0.0);
        assert_eq!(PLOT.y(-99.0), PLOT.height);
        assert_eq!(PLOT.y(f32::NAN), 120.0);
        assert_eq!(PLOT.y(f32::INFINITY), 120.0);
    }

    #[test]
    fn number_formatting_uses_decimal_point() {
        assert_eq!(num(2.5, 1), "2.5");
        assert_eq!(signed(2.5, 1), "+2.5");
        assert_eq!(signed(-3.0, 1), "-3.0");
        assert_eq!(signed(-0.01, 1), "0.0");
        assert_eq!(signed(0.0, 1), "0.0");
        assert_eq!(num(f32::NAN, 1), "0.0");
        assert_eq!(freq(80.0), "80 Hz");
        assert_eq!(freq(3500.0), "3.5 kHz");
        assert_eq!(freq(10000.0), "10 kHz");
    }

    #[test]
    fn band_cards_list_high_pass_then_bands() {
        let p = builtin("voice-boost").unwrap().preset;
        let cards = band_cards(&p);
        assert_eq!(cards.len(), p.eq.len() + 1);
        assert_eq!(cards[0].kind, "High-pass");
        assert_eq!(cards[0].freq, "80 Hz");
        assert_eq!(cards[0].band, None);
        assert_eq!(cards[1].title, "Band 2");
        assert_eq!(cards[1].band, Some(0));
        assert_eq!(cards[1].detail, "-3.0 dB, Q 1.2");
    }

    #[test]
    fn every_builtin_gives_finite_geometry() {
        for b in preset::builtin::builtin_presets() {
            let c = eq_curve(&b.preset, PLOT, 96);
            assert!(
                !c.commands.contains("NaN") && !c.commands.contains("inf"),
                "{}",
                b.id
            );
            for n in &c.nodes {
                assert!(n.x.is_finite() && n.y.is_finite());
                assert!((0.0..=PLOT.height).contains(&n.y));
            }
        }
    }
}
