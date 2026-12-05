//! Model tampilan portabel (tanpa Slint, diuji di Linux): geometri kurva EQ,
//! teks kartu band, dan format angka (titik desimal, teks UI berbahasa Inggris).
//!
//! Kurva dihitung dari koefisien biquad yang sama dengan `dsp-core`
//! ([`dsp_core::biquad::Coeffs`]), jadi grafik menggambarkan apa yang
//! benar-benar diproses: blok high-pass rantai ditambah semua band EQ.

use dsp_core::biquad::Coeffs;
use dsp_core::params::{limits, BandKind};
use preset::schema::{Band, BandType, Preset};

/// Sample rate rantai (48 kHz).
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

/// Titik terdekat dari posisi (`px`, `py`, piksel area grafik) dalam jarak
/// `radius` piksel. Hasilnya indeks band di `preset.eq`.
pub fn nearest_node(nodes: &[Node], px: f32, py: f32, radius: f32) -> Option<usize> {
    nodes
        .iter()
        .map(|n| (n.band, (n.x - px).hypot(n.y - py)))
        .filter(|(_, d)| d.is_finite() && *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(band, _)| band)
}

/// Bulatkan frekuensi ke 3 angka penting (mis. 1234 Hz menjadi 1230 Hz).
fn round_freq(f: f32) -> f32 {
    let step = 10f32.powi(f.log10().floor() as i32 - 2).max(1.0);
    (f / step).round() * step
}

/// Band setelah titiknya digeser `dx`, `dy` (pecahan lebar dan tinggi grafik,
/// relatif terhadap posisi saat ditekan): geser mendatar mengubah frekuensi
/// pada skala log, tegak mengubah gain. Band tanpa gain (high-pass,
/// low-pass) hanya berubah frekuensinya. Hasil selalu di dalam batas preset;
/// gain di luar rentang grafik dari preset impor tidak dipotong mendadak.
pub fn drag_band(start: Band, dx: f32, dy: f32) -> Band {
    let (dx, dy) = (
        if dx.is_finite() { dx } else { 0.0 },
        if dy.is_finite() { dy } else { 0.0 },
    );
    let (f_lo, f_hi) = limits::BAND_FREQ_HZ;
    let freq = (start.freq_hz * (F_MAX / F_MIN).powf(dx)).clamp(f_lo, f_hi);
    let mut b = Band {
        freq_hz: round_freq(freq).clamp(f_lo, f_hi),
        ..start
    };
    if matches!(
        start.kind,
        BandType::Peak | BandType::LowShelf | BandType::HighShelf
    ) {
        let lo = (-DB_RANGE).min(start.gain_db).max(limits::BAND_GAIN_DB.0);
        let hi = DB_RANGE.max(start.gain_db).min(limits::BAND_GAIN_DB.1);
        let g = (start.gain_db - dy * 2.0 * DB_RANGE).clamp(lo, hi);
        b.gain_db = (g * 10.0).round() / 10.0;
    }
    b
}

/// Urutan tipe band saat diganti dari kartu.
pub const BAND_KINDS: [BandType; 5] = [
    BandType::Peak,
    BandType::LowShelf,
    BandType::HighShelf,
    BandType::HighPass,
    BandType::LowPass,
];

/// Band dengan tipe berikutnya (`step` > 0) atau sebelumnya (`step` < 0) di
/// [`BAND_KINDS`], berputar. Frekuensi dan gain dipertahankan (gain diabaikan
/// oleh high-pass dan low-pass, dan kembali berlaku bila tipenya dikembalikan).
/// Q dikembalikan ke [`DEFAULT_Q`] bila tipe baru bukan Peak: Q tinggi dari
/// Peak yang sempit akan menjadi puncak resonansi tajam pada shelf, high-pass,
/// dan low-pass, dan setiap klik langsung terdengar di mic.
pub fn cycle_kind(b: Band, step: i32) -> Band {
    let n = BAND_KINDS.len() as i32;
    let i = BAND_KINDS.iter().position(|k| *k == b.kind).unwrap_or(0) as i32;
    let kind = BAND_KINDS[(i + step.signum()).rem_euclid(n) as usize];
    let q = if kind == b.kind || kind == BandType::Peak {
        b.q
    } else {
        DEFAULT_Q
    };
    Band { kind, q, ..b }
}

/// Q tanpa puncak resonansi (Butterworth) untuk shelf, high-pass, dan low-pass.
pub const DEFAULT_Q: f32 = 0.707;

/// Teks Q untuk kartu dan tooltip: dua desimal, tanpa nol di belakang.
pub fn q_label(q: f32) -> String {
    format!(
        "Q {}",
        num(q, 2).trim_end_matches('0').trim_end_matches('.')
    )
}

/// Faktor satu langkah Q (sekitar sepertiga oktaf lebar pita).
const Q_STEP: f32 = 1.25;

/// Bulatkan Q: 0,05 di bawah 1, 0,1 di atasnya.
fn round_q(q: f32) -> f32 {
    let step = if q < 1.0 { 0.05 } else { 0.1 };
    ((q / step).round() * step * 100.0).round() / 100.0
}

/// Band dengan Q satu langkah lebih besar (`step` > 0) atau lebih kecil.
/// Dibulatkan dan selalu di dalam batas preset; nilai tidak sah menjadi 0,707.
pub fn step_q(b: Band, step: i32) -> Band {
    let (lo, hi) = limits::BAND_Q;
    let q = if b.q.is_finite() {
        b.q.clamp(lo, hi)
    } else {
        core::f32::consts::FRAC_1_SQRT_2
    };
    let s = step.signum();
    let mut next = round_q(q * Q_STEP.powi(s)).clamp(lo, hi);
    if s != 0 && next == round_q(q) {
        // Pembulatan menahan nilai di tempat: maju satu langkah bulat.
        let unit = if q < 1.0 { 0.05 } else { 0.1 };
        next = round_q(q + unit * s as f32).clamp(lo, hi);
    }
    Band { q: next, ..b }
}

/// Bagian EQ preset (high-pass rantai dan band) berbeda dari `base`.
pub fn eq_differs(p: &Preset, base: &Preset) -> bool {
    p.eq != base.eq || p.high_pass != base.high_pass
}

/// Keadaan gain mic Windows (IAudioEndpointVolume) untuk mic yang dipasangi.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MicGain {
    /// Belum dibaca.
    Unknown,
    /// MicStudio belum terpasang: tidak ada mic yang diatur.
    NotInstalled,
    /// Mic yang dipasangi tidak tersambung.
    Disconnected,
    /// Volume input Windows (skalar 0..1) dan status bisu.
    Level { scalar: f32, muted: bool },
    /// Windows menolak atau gagal membaca/mengatur.
    Failed,
}

/// Tampilan slider gain mic: (aktif, persen 0..100, bisu, teks bila tidak aktif).
pub fn mic_gain_view(g: MicGain) -> (bool, f32, bool, &'static str) {
    match g {
        MicGain::Level { scalar, muted } => {
            let s = if scalar.is_finite() {
                scalar.clamp(0.0, 1.0)
            } else {
                0.0
            };
            (true, (s * 100.0).round(), muted, "")
        }
        MicGain::Unknown => (false, 0.0, false, "Reading..."),
        MicGain::NotInstalled => (false, 0.0, false, "Not installed"),
        MicGain::Disconnected => (false, 0.0, false, "Mic not connected"),
        MicGain::Failed => (false, 0.0, false, "Unavailable"),
    }
}

/// Persen slider (0..100) ke skalar Windows, dibulatkan ke 1% seperti
/// pengaturan Sound Windows. `None` untuk NaN/Inf.
pub fn mic_gain_scalar(percent: f32) -> Option<f32> {
    percent
        .is_finite()
        .then(|| percent.round().clamp(0.0, 100.0) / 100.0)
}

/// Bawah skala meter (dB), sama dengan batas bawah ambang gate agar garis
/// gate di meter "masuk" sejajar dengan levelnya.
pub const METER_FLOOR_DB: f32 = -90.0;

/// Puncak linear ke posisi meter 0..1 pada skala dB -90..0.
pub fn meter_pos(linear: f32) -> f32 {
    if !linear.is_finite() || linear <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * linear.log10();
    ((db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0)
}

/// Gerak meter: naik langsung ke puncak baru, turun paling banyak `fall`
/// per langkah agar mudah dibaca.
pub fn meter_step(prev: f32, target: f32, fall: f32) -> f32 {
    let prev = if prev.is_finite() {
        prev.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let target = if target.is_finite() {
        target.clamp(0.0, 1.0)
    } else {
        0.0
    };
    target.max(prev - fall.max(0.0))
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
    /// Gain saja (`-3.0 dB`), kosong untuk tipe tanpa gain.
    pub gain: String,
    /// Q saja (`Q 1.2`), kosong untuk high-pass rantai.
    pub q: String,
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
            gain: String::new(),
            q: String::new(),
            band: None,
        });
    }
    for (i, b) in p.eq.iter().enumerate() {
        let q = q_label(b.q);
        let gain = match b.kind {
            BandType::Peak | BandType::LowShelf | BandType::HighShelf => {
                format!("{} dB", signed(b.gain_db, 1))
            }
            BandType::HighPass | BandType::LowPass => String::new(),
        };
        let detail = if gain.is_empty() {
            q.clone()
        } else {
            format!("{gain}, {q}")
        };
        v.push(BandCard {
            title: String::new(),
            kind: kind_label(b.kind).into(),
            freq: freq(b.freq_hz),
            detail,
            gain,
            q,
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

    #[test]
    fn meter_scale_matches_gate_scale_and_falls_slowly() {
        assert_eq!(meter_pos(1.0), 1.0);
        assert_eq!(meter_pos(0.0), 0.0);
        assert_eq!(meter_pos(f32::NAN), 0.0);
        assert_eq!(meter_pos(4.0), 1.0);
        // -45 dBFS di tengah, sama dengan garis gate -45 dB ((g + 90) / 90).
        assert!((meter_pos(10f32.powf(-45.0 / 20.0)) - 0.5).abs() < 1e-4);
        assert_eq!(meter_step(0.2, 0.8, 0.05), 0.8);
        assert!((meter_step(0.8, 0.0, 0.05) - 0.75).abs() < 1e-6);
        assert_eq!(meter_step(0.02, 0.0, 0.05), 0.0);
        assert_eq!(meter_step(f32::NAN, f32::INFINITY, 0.05), 0.0);
    }

    #[test]
    fn mic_gain_view_and_scalar_are_bounded() {
        assert_eq!(
            mic_gain_view(MicGain::Level {
                scalar: 0.734,
                muted: true
            }),
            (true, 73.0, true, "")
        );
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            let (on, pct, _, _) = mic_gain_view(MicGain::Level {
                scalar: bad,
                muted: false,
            });
            assert!(on && pct == 0.0, "{bad}");
        }
        assert_eq!(
            mic_gain_view(MicGain::Level {
                scalar: 3.0,
                muted: false
            })
            .1,
            100.0
        );
        for g in [
            MicGain::Unknown,
            MicGain::NotInstalled,
            MicGain::Disconnected,
            MicGain::Failed,
        ] {
            let (on, _, _, note) = mic_gain_view(g);
            assert!(!on && !note.is_empty());
        }
        assert_eq!(mic_gain_scalar(42.4), Some(0.42));
        assert_eq!(mic_gain_scalar(150.0), Some(1.0));
        assert_eq!(mic_gain_scalar(-3.0), Some(0.0));
        assert_eq!(mic_gain_scalar(f32::NAN), None);
    }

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
    fn card_shows_gain_and_q_for_every_kind() {
        let mut b = peak(1000.0, -3.0);
        b.q = 0.75;
        let p = Preset {
            eq: vec![
                b,
                Band {
                    kind: BandType::LowShelf,
                    ..b
                },
                Band {
                    kind: BandType::LowPass,
                    ..b
                },
            ],
            ..builtin("flat").unwrap().preset
        };
        let cards = band_cards(&p);
        assert_eq!(cards[0].detail, "-3.0 dB, Q 0.75");
        assert_eq!(cards[1].kind, "Low shelf");
        assert_eq!(cards[1].detail, "-3.0 dB, Q 0.75");
        assert_eq!(cards[2].kind, "Low-pass");
        assert_eq!(cards[2].detail, "Q 0.75");
        assert_eq!(cards[2].gain, "");
        assert_eq!(cards[0].q, "Q 0.75");
    }

    #[test]
    fn kind_cycles_both_ways_and_keeps_values() {
        let b = Band {
            q: 8.0,
            ..peak(500.0, 2.0)
        };
        let mut k = b;
        for want in [
            BandType::LowShelf,
            BandType::HighShelf,
            BandType::HighPass,
            BandType::LowPass,
            BandType::Peak,
        ] {
            k = cycle_kind(k, 1);
            assert_eq!(k.kind, want);
            assert_eq!((k.freq_hz, k.gain_db), (b.freq_hz, b.gain_db));
            // Q tinggi tidak dibawa ke tipe selain Peak (tanpa puncak resonansi).
            assert_eq!(k.q, DEFAULT_Q);
        }
        assert_eq!(cycle_kind(b, -1).kind, BandType::LowPass);
        assert_eq!(cycle_kind(b, -1).q, DEFAULT_Q);
        // Tipe yang sama atau kembali ke Peak: Q dipertahankan.
        assert_eq!(cycle_kind(b, 0), b);
        let lp = Band {
            kind: BandType::LowPass,
            q: 2.0,
            ..b
        };
        assert_eq!(cycle_kind(lp, 1).q, 2.0);
    }

    #[test]
    fn q_steps_are_rounded_monotonic_and_bounded() {
        let b = peak(1000.0, 0.0);
        assert_eq!(step_q(b, 1).q, 1.3);
        assert_eq!(step_q(b, -1).q, 0.8);
        assert_eq!(step_q(b, 0).q, 1.0);
        // Naik terus sampai batas atas, turun terus sampai batas bawah.
        let (lo, hi) = limits::BAND_Q;
        let mut up = b;
        for _ in 0..60 {
            let n = step_q(up, 1);
            assert!(n.q > up.q || n.q == hi, "{} -> {}", up.q, n.q);
            up = n;
        }
        assert_eq!(up.q, hi);
        let mut down = b;
        for _ in 0..60 {
            let n = step_q(down, -1);
            assert!(n.q < down.q || n.q == lo, "{} -> {}", down.q, n.q);
            down = n;
        }
        assert_eq!(down.q, lo);
        for bad in [f32::NAN, f32::INFINITY, -1.0, 1000.0] {
            let r = step_q(Band { q: bad, ..b }, 1);
            assert!(r.q.is_finite() && (lo..=hi).contains(&r.q), "{bad}");
        }
        // Hasil selalu lolos validasi preset.
        let mut p = builtin("voice-boost").unwrap().preset;
        for i in 0..p.eq.len() {
            p.eq[i] = cycle_kind(step_q(p.eq[i], 1), 1);
        }
        p.validate().unwrap();
    }

    fn peak(freq_hz: f32, gain_db: f32) -> Band {
        Band {
            kind: BandType::Peak,
            freq_hz,
            gain_db,
            q: 1.0,
        }
    }

    #[test]
    fn drag_moves_frequency_on_log_scale_and_gain_vertically() {
        let b = peak(1000.0, 0.0);
        assert_eq!(drag_band(b, 0.0, 0.0), b, "tanpa geseran tidak berubah");
        // Satu dekade = 1/3 lebar grafik (20 Hz..20 kHz).
        assert_eq!(drag_band(b, 1.0 / 3.0, 0.0).freq_hz, 10_000.0);
        assert_eq!(drag_band(b, -1.0 / 3.0, 0.0).freq_hz, 100.0);
        // Ke atas (dy negatif) menaikkan gain; seperempat tinggi = 6 dB.
        assert_eq!(drag_band(b, 0.0, -0.25).gain_db, 6.0);
        assert_eq!(drag_band(b, 0.0, 0.25).gain_db, -6.0);
        assert_eq!(drag_band(b, 0.0, 0.0).q, 1.0, "Q tidak disentuh");
        // Dibulatkan: 3 angka penting dan 0,1 dB.
        let r = drag_band(peak(1234.0, 0.0), 0.0, -0.0123);
        assert_eq!(r.freq_hz, 1230.0);
        assert_eq!(r.gain_db, 0.3);
    }

    #[test]
    fn drag_stays_inside_limits() {
        let b = peak(1000.0, 0.0);
        let far = drag_band(b, 5.0, -5.0);
        assert_eq!(far.freq_hz, limits::BAND_FREQ_HZ.1);
        assert_eq!(far.gain_db, DB_RANGE);
        let low = drag_band(b, -5.0, 5.0);
        assert_eq!(low.freq_hz, limits::BAND_FREQ_HZ.0);
        assert_eq!(low.gain_db, -DB_RANGE);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(drag_band(b, bad, bad), b);
        }
        // Gain preset impor di luar rentang grafik tidak dipotong ke 12 dB.
        let big = peak(1000.0, 18.0);
        assert_eq!(drag_band(big, 0.0, 0.0).gain_db, 18.0);
        assert_eq!(drag_band(big, 0.0, -1.0).gain_db, 18.0);
        // High-pass di EQ hanya berubah frekuensinya.
        let hp = Band {
            kind: BandType::HighPass,
            freq_hz: 100.0,
            gain_db: 0.0,
            q: 0.7,
        };
        assert_eq!(drag_band(hp, 0.0, -0.5).gain_db, 0.0);
        // Hasil selalu lolos validasi preset.
        let mut p = builtin("voice-boost").unwrap().preset;
        for (i, (dx, dy)) in [(3.0, -3.0), (-3.0, 3.0), (0.37, 0.11)]
            .into_iter()
            .enumerate()
        {
            let k = i % p.eq.len();
            p.eq[k] = drag_band(p.eq[k], dx, dy);
            p.validate().unwrap();
        }
    }

    #[test]
    fn nearest_node_within_radius() {
        let nodes = [
            Node {
                x: 100.0,
                y: 50.0,
                band: 0,
            },
            Node {
                x: 110.0,
                y: 50.0,
                band: 1,
            },
            Node {
                x: 400.0,
                y: 80.0,
                band: 2,
            },
        ];
        assert_eq!(nearest_node(&nodes, 108.0, 52.0, 14.0), Some(1));
        assert_eq!(nearest_node(&nodes, 395.0, 85.0, 14.0), Some(2));
        assert_eq!(nearest_node(&nodes, 250.0, 50.0, 14.0), None);
        assert_eq!(nearest_node(&[], 0.0, 0.0, 14.0), None);
        assert_eq!(nearest_node(&nodes, f32::NAN, 0.0, 14.0), None);
    }

    #[test]
    fn eq_difference_ignores_dynamics() {
        let base = builtin("voice-boost").unwrap().preset;
        let mut p = base.clone();
        p.gate.threshold_db = -30.0;
        assert!(!eq_differs(&p, &base));
        p.eq[0].gain_db += 1.0;
        assert!(eq_differs(&p, &base));
        let mut h = base.clone();
        h.high_pass.freq_hz = 120.0;
        assert!(eq_differs(&h, &base));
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
