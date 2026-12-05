//! Rantai lengkap: gain -> high-pass -> noise suppression -> gate -> EQ ->
//! kompresor -> limiter, dengan saklar Efek Aktif/Mati (crossfade) dan
//! fail-open.
//!
//! Struktur waktu: masukan dikumpulkan per frame 10 ms (FIFO), sehingga blok
//! berbasis frame (noise suppression) bisa dipakai pada ukuran buffer host
//! berapa pun. Latensi total konstan: 1 frame + latensi NS + latensi limiter,
//! baik efek aktif maupun mati, supaya pergantian tidak menggeser waktu.

use std::sync::Arc;

use crate::biquad::{Biquad, Coeffs};
use crate::dynamics::{Compressor, CompressorConfig, Gate, GateConfig, Limiter, LimiterConfig};
use crate::meter::{MeterSnapshot, Meters};
use crate::ns::{create_suppressor, DelayLine, NoiseSuppressor, NsProfile};
use crate::params::{BandKind, ChainParams, MAX_EQ_BANDS};
use crate::util::{db_to_lin, sanitize_sample};

/// Sample rate yang diterima. Di luar rentang ini [`Processor::new`] gagal
/// dan pemanggil (APO) harus melewatkan audio apa adanya.
pub const MIN_SAMPLE_RATE: u32 = 8_000;
pub const MAX_SAMPLE_RATE: u32 = 192_000;

/// Smoothing koefisien filter dihitung per sub-blok sebesar ini.
const SMOOTH_BLOCK: usize = 16;
/// Konstanta waktu smoothing parameter (ms).
const PARAM_SMOOTH_MS: f32 = 20.0;

/// Frame keluaran NS yang dibuang (diganti suara asli) setelah NS mulai
/// berjalan lagi. RNNoise menyimpan riwayat pitch sekitar 36 ms, jadi 4 frame
/// (40 ms); 2 frame masih menyisakan sekitar -55 dBFS audio lama.
const NS_WARMUP_FRAMES: u8 = 4;

/// Parameter yang sudah dikompilasi (koefisien filter dan konstanta waktu).
/// Dihitung di luar thread audio, `Copy`, dan bisa dikirim lewat
/// [`crate::exchange`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledParams {
    pub sample_rate: u32,
    pub gain_lin: f32,
    pub high_pass: Coeffs,
    pub ns_enabled: bool,
    pub ns_strength: f32,
    pub gate: GateConfig,
    pub eq: [Coeffs; MAX_EQ_BANDS],
    pub compressor: CompressorConfig,
    pub limiter: LimiterConfig,
}

impl CompiledParams {
    /// Kompilasi parameter. Nilai selalu disanitasi lebih dulu.
    pub fn compile(params: &ChainParams, sample_rate: u32) -> Self {
        let p = params.sanitized();
        let sr = sample_rate as f32;
        let high_pass = if p.high_pass.enabled {
            Coeffs::design(
                BandKind::HighPass,
                p.high_pass.freq_hz,
                0.0,
                core::f32::consts::FRAC_1_SQRT_2,
                sr,
            )
        } else {
            Coeffs::IDENTITY
        };
        let mut eq = [Coeffs::IDENTITY; MAX_EQ_BANDS];
        for (c, b) in eq.iter_mut().zip(p.eq.iter()) {
            let flat_gain = matches!(
                b.kind,
                BandKind::Peak | BandKind::LowShelf | BandKind::HighShelf
            ) && b.gain_db == 0.0;
            *c = if flat_gain {
                Coeffs::IDENTITY
            } else {
                Coeffs::design(b.kind, b.freq_hz, b.gain_db, b.q, sr)
            };
        }
        Self {
            sample_rate,
            gain_lin: db_to_lin(p.gain_db),
            high_pass,
            ns_enabled: p.noise.enabled,
            ns_strength: if p.noise.enabled {
                p.noise.strength
            } else {
                0.0
            },
            gate: GateConfig::new(&p.gate, sr),
            eq,
            compressor: CompressorConfig::new(&p.compressor, sr),
            limiter: LimiterConfig::new(&p.limiter, sr),
        }
    }
}

/// Kesalahan saat membuat [`Processor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitError {
    UnsupportedSampleRate(u32),
}

impl core::fmt::Display for InitError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            InitError::UnsupportedSampleRate(sr) => write!(f, "sample rate {sr} not supported"),
        }
    }
}

impl std::error::Error for InitError {}

/// Pengolah mono lengkap. Semua buffer dialokasikan di [`Processor::new`].
pub struct Processor {
    sample_rate: u32,
    frame: usize,
    cfg: CompiledParams,

    // FIFO frame.
    in_fifo: Vec<f32>,
    out_fifo: Vec<f32>,
    fifo_pos: usize,
    dry: Vec<f32>,
    work: Vec<f32>,
    ns_out: Vec<f32>,

    // Blok.
    gain: f32,
    high_pass: Biquad,
    ns: Option<Box<dyn NoiseSuppressor>>,
    ns_dry: DelayLine,
    ns_mix: f32,
    gate: Gate,
    eq: [Biquad; MAX_EQ_BANDS],
    compressor: Compressor,
    limiter: Limiter,

    // Saklar efek dan jalur suara asli.
    bypass_dry: DelayLine,
    effects_enabled: bool,
    wet_mix: f32,
    needs_reset: bool,
    /// Jumlah frame berturut-turut NS sudah berjalan. Selama kurang dari
    /// [`NS_WARMUP_FRAMES`], keluaran RNNoise masih memuat audio lama dan
    /// dibuang.
    ns_run_frames: u8,
    /// Pertukaran suppressor diminta: campuran NS diturunkan ke 0 (suara
    /// asli) dulu agar penukaran tidak melompat (lihat
    /// [`Processor::prepare_suppressor_swap`]).
    ns_fade_out: bool,
    smooth_t: f32,
    gain_coef: f32,

    meters: Arc<Meters>,
}

impl Processor {
    /// Buat pengolah. Efek mulai **mati** (suara asli) sampai
    /// [`Processor::set_effects_enabled`] dipanggil, sesuai prinsip
    /// pemasangan pertama dalam mode bypass.
    pub fn new(sample_rate: u32, profile: NsProfile) -> Result<Self, InitError> {
        let ns = if (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            create_suppressor(profile, sample_rate)
        } else {
            None
        };
        Self::with_suppressor(sample_rate, ns)
    }

    /// Buat pengolah dengan model noise suppression tertentu (atau tanpa).
    /// Model yang sample rate atau ukuran framenya tidak cocok diabaikan.
    pub fn with_suppressor(
        sample_rate: u32,
        ns: Option<Box<dyn NoiseSuppressor>>,
    ) -> Result<Self, InitError> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
            return Err(InitError::UnsupportedSampleRate(sample_rate));
        }
        let frame = (sample_rate / 100) as usize;
        let ns = ns.filter(|n| n.sample_rate() == sample_rate && n.frame_size() == frame);
        let ns_latency = ns.as_ref().map_or(0, |n| n.latency());
        let lookahead = ((sample_rate as usize) / 1000).max(1);
        let limiter = Limiter::new(lookahead);
        let wet_latency = ns_latency + limiter.latency();
        let cfg = CompiledParams::compile(&ChainParams::default(), sample_rate);
        let block_samples = SMOOTH_BLOCK as f32;
        let smooth_t =
            1.0 - (-block_samples / (PARAM_SMOOTH_MS * 0.001 * sample_rate as f32)).exp();
        let mut p = Self {
            sample_rate,
            frame,
            cfg,
            in_fifo: vec![0.0; frame],
            out_fifo: vec![0.0; frame],
            fifo_pos: 0,
            dry: vec![0.0; frame],
            work: vec![0.0; frame],
            ns_out: vec![0.0; frame],
            gain: cfg.gain_lin,
            high_pass: Biquad::default(),
            ns,
            ns_dry: DelayLine::new(ns_latency),
            ns_mix: 0.0,
            gate: Gate::default(),
            eq: [Biquad::default(); MAX_EQ_BANDS],
            compressor: Compressor::default(),
            limiter,
            bypass_dry: DelayLine::new(wet_latency),
            effects_enabled: false,
            wet_mix: 0.0,
            needs_reset: true,
            // State RNNoise baru: tidak ada audio lama.
            ns_run_frames: NS_WARMUP_FRAMES,
            ns_fade_out: false,
            smooth_t,
            gain_coef: crate::util::time_coef(PARAM_SMOOTH_MS, sample_rate as f32),
            meters: Arc::new(Meters::default()),
        };
        p.apply_compiled(&cfg);
        p.snap_params();
        Ok(p)
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn frame_size(&self) -> usize {
        self.frame
    }

    /// Latensi total (sampel) dari masukan ke keluaran.
    pub fn latency(&self) -> usize {
        self.frame + self.bypass_dry.delay()
    }

    /// Nama model noise suppression aktif, atau `None` bila tidak ada.
    pub fn suppressor_name(&self) -> Option<&'static str> {
        self.ns.as_ref().map(|n| n.name())
    }

    /// Tukar model noise suppression di tempat (thread audio; tanpa alokasi
    /// dan dealokasi: isi `new` dan model lama saling ditukar, jadi `new`
    /// berisi model lama sesudahnya). Hanya bila model baru cocok sample
    /// rate, ukuran frame, dan **latensi** model lama, sehingga latensi rantai
    /// tidak berubah. Sesudah ditukar, NS melewati masa pemanasan (suara asli)
    /// lalu fade-in 10 ms. Mengembalikan `false` (tanpa perubahan) bila ditolak.
    pub fn swap_suppressor(&mut self, new: &mut Box<dyn NoiseSuppressor>) -> bool {
        self.ns_fade_out = false;
        let Some(cur) = self.ns.as_mut() else {
            return false;
        };
        if new.sample_rate() != self.sample_rate
            || new.frame_size() != self.frame
            || new.latency() != self.ns_dry.delay()
        {
            return false;
        }
        std::mem::swap(cur, new);
        self.ns_run_frames = 0;
        self.ns_mix = 0.0;
        true
    }

    /// Minta pertukaran suppressor. Mengembalikan `true` bila keluaran sudah
    /// berupa suara asli (campuran NS 0, NS tidak berjalan, atau masih dalam
    /// masa pemanasan) sehingga [`Self::swap_suppressor`] tidak menimbulkan
    /// lompatan. Bila `false`, campuran NS diturunkan ke 0 selama satu frame
    /// (10 ms) pada pemrosesan berikutnya; panggil lagi sesudahnya.
    pub fn prepare_suppressor_swap(&mut self) -> bool {
        if self.ns.is_none() || self.ns_mix <= 0.0 || self.ns_run_frames <= NS_WARMUP_FRAMES {
            return true;
        }
        self.ns_fade_out = true;
        false
    }

    /// Meter bersama untuk UI.
    pub fn meters(&self) -> Arc<Meters> {
        Arc::clone(&self.meters)
    }

    pub fn meter_snapshot(&self) -> MeterSnapshot {
        self.meters.snapshot()
    }

    /// Kompilasi dan pasang parameter. Melakukan perhitungan trigonometri;
    /// untuk thread audio gunakan [`CompiledParams`] lewat
    /// [`crate::exchange`] lalu [`Processor::apply_compiled`].
    pub fn set_params(&mut self, params: &ChainParams) {
        let c = CompiledParams::compile(params, self.sample_rate);
        self.apply_compiled(&c);
    }

    /// Pasang parameter yang sudah dikompilasi. Aman untuk thread audio.
    /// Parameter untuk sample rate lain ditolak (mengembalikan `false`).
    pub fn apply_compiled(&mut self, c: &CompiledParams) -> bool {
        if c.sample_rate != self.sample_rate {
            return false;
        }
        self.cfg = *c;
        self.high_pass.target = c.high_pass;
        for (b, t) in self.eq.iter_mut().zip(c.eq.iter()) {
            b.target = *t;
        }
        true
    }

    /// Lompat langsung ke parameter target tanpa smoothing.
    fn snap_params(&mut self) {
        self.gain = self.cfg.gain_lin;
        self.high_pass.snap();
        for b in self.eq.iter_mut() {
            b.snap();
        }
        self.ns_mix = self.cfg.ns_strength;
    }

    /// Saklar Efek Aktif/Mati. Pergantian di-crossfade selama satu frame
    /// (10 ms) sehingga tidak berbunyi klik. Saat mati, suara asli dikirim
    /// dan blok efek tidak dihitung (hemat CPU); parameter tetap bisa diubah.
    pub fn set_effects_enabled(&mut self, enabled: bool) {
        self.effects_enabled = enabled;
    }

    pub fn effects_enabled(&self) -> bool {
        self.effects_enabled
    }

    /// Kosongkan semua state audio (misalnya saat stream dimulai ulang).
    pub fn reset(&mut self) {
        self.in_fifo.iter_mut().for_each(|v| *v = 0.0);
        self.out_fifo.iter_mut().for_each(|v| *v = 0.0);
        self.fifo_pos = 0;
        self.bypass_dry.reset();
        // Hanya di reset penuh (awal stream), bukan saat parameter berubah:
        // tanpa ini sisa audio sesi sebelumnya ikut keluar dari NS.
        if let Some(ns) = self.ns.as_mut() {
            ns.reset();
        }
        self.ns_out.iter_mut().for_each(|v| *v = 0.0);
        // NS sudah di-flush dengan keheningan: tidak perlu masa pemanasan.
        self.ns_run_frames = NS_WARMUP_FRAMES;
        self.reset_effect_state();
        self.wet_mix = if self.effects_enabled { 1.0 } else { 0.0 };
    }

    fn reset_effect_state(&mut self) {
        self.high_pass.reset();
        for b in self.eq.iter_mut() {
            b.reset();
        }
        self.gate.reset();
        self.compressor.reset();
        self.limiter.reset();
        self.ns_dry.reset();
        self.snap_params();
        self.needs_reset = false;
    }

    /// Proses buffer mono di tempat. Ukuran buffer bebas (termasuk 0).
    /// Bebas alokasi, lock, dan panic.
    pub fn process(&mut self, buf: &mut [f32]) {
        for s in buf.iter_mut() {
            // `fifo_pos < frame` selalu benar; `get` dipakai agar tidak
            // mungkin panic walau invarian rusak.
            let pos = self.fifo_pos;
            let out = match (self.out_fifo.get(pos), self.in_fifo.get_mut(pos)) {
                (Some(&o), Some(i)) => {
                    *i = *s;
                    o
                }
                _ => {
                    self.fifo_pos = 0;
                    *s
                }
            };
            *s = out;
            self.fifo_pos += 1;
            if self.fifo_pos >= self.frame {
                self.fifo_pos = 0;
                self.process_frame();
            }
        }
    }

    /// Proses masukan ke keluaran terpisah. Panjang yang dipakai adalah
    /// panjang terpendek di antara keduanya.
    pub fn process_into(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len().min(output.len());
        output[..n].copy_from_slice(&input[..n]);
        self.process(&mut output[..n]);
    }

    fn process_frame(&mut self) {
        // 1. Sanitasi masukan.
        let mut in_peak = 0.0f32;
        for (d, &x) in self.dry.iter_mut().zip(self.in_fifo.iter()) {
            let v = sanitize_sample(x);
            in_peak = in_peak.max(v.abs());
            *d = v;
        }

        let target_mix = if self.effects_enabled { 1.0 } else { 0.0 };
        let wet_active = self.wet_mix > 0.0 || target_mix > 0.0;
        let mut vad = 0.0;

        if wet_active {
            if self.needs_reset {
                // Efek baru dinyalakan setelah mati: mulai dari state bersih.
                self.reset_effect_state();
            }
            self.work.copy_from_slice(&self.dry);
            vad = self.run_wet();
        } else {
            self.needs_reset = true;
            // NS tidak berjalan selama efek mati; state-nya menjadi basi.
            self.ns_run_frames = 0;
        }

        // 2. Crossfade suara asli (ditunda sesuai latensi jalur efek) dan
        //    hasil efek. Ramp linear sepanjang satu frame.
        let step = 1.0 / self.frame as f32;
        let mut out_peak = 0.0f32;
        let mut faulted = false;
        for ((o, &d), &w) in self
            .out_fifo
            .iter_mut()
            .zip(self.dry.iter())
            .zip(self.work.iter())
        {
            let dry = self.bypass_dry.process(d);
            if self.wet_mix < target_mix {
                self.wet_mix = (self.wet_mix + step).min(1.0);
            } else if self.wet_mix > target_mix {
                self.wet_mix = (self.wet_mix - step).max(0.0);
            }
            let y = if wet_active {
                // Selama crossfade suara asli bisa > 0 dBFS; batasi agar
                // keluaran saat efek aktif selalu <= 0 dBFS.
                (dry + (w - dry) * self.wet_mix).clamp(-1.0, 1.0)
            } else {
                dry
            };
            let y = if y.is_finite() {
                y
            } else {
                faulted = true;
                dry
            };
            out_peak = out_peak.max(y.abs());
            *o = y;
        }

        // 3. Fail-open numerik: state rusak -> reset efek, frame ini sudah
        //    memakai suara asli untuk sampel yang tidak finite.
        if faulted || !self.state_is_finite() {
            self.meters.add_fault();
            self.needs_reset = true;
        }

        self.meters.store_frame(
            in_peak,
            out_peak,
            self.gate.is_open(),
            self.compressor.reduction_db(),
            vad,
        );
    }

    fn state_is_finite(&mut self) -> bool {
        let mut ok = self.high_pass.check_and_repair();
        for b in self.eq.iter_mut() {
            ok &= b.check_and_repair();
        }
        ok && self.gain.is_finite()
            && self.ns_mix.is_finite()
            && self.gate.gain().is_finite()
            && self.compressor.reduction_db().is_finite()
            && self.limiter.gain().is_finite()
    }

    /// Jalankan blok efek pada `self.work`. Mengembalikan probabilitas suara.
    fn run_wet(&mut self) -> f32 {
        let cfg = self.cfg;
        let gain_coef = self.gain_coef;

        // Gain + high-pass.
        for (i, s) in self.work.iter_mut().enumerate() {
            if i % SMOOTH_BLOCK == 0 {
                self.high_pass.smooth(self.smooth_t);
            }
            self.gain = cfg.gain_lin + (self.gain - cfg.gain_lin) * gain_coef;
            let x = *s * self.gain;
            *s = if self.high_pass.is_identity() {
                x
            } else {
                self.high_pass.process(x)
            };
        }

        // Noise suppression dengan campuran asli/hasil yang diselaraskan.
        let mut vad = 0.0;
        let strength = cfg.ns_strength;
        if let Some(ns) = self.ns.as_mut() {
            let active = self.ns_mix > 0.0 || strength > 0.0;
            if active {
                vad = ns.process_frame(&self.work, &mut self.ns_out);
            }
            // Beberapa frame pertama setelah NS tidak berjalan (efek dinyalakan
            // ulang, NS baru diaktifkan): keluarannya sisa audio lama, jadi
            // pakai suara asli dan mulai campuran dari 0 (fade-in).
            self.ns_run_frames = if active {
                self.ns_run_frames.saturating_add(1)
            } else {
                0
            };
            let fresh = self.ns_run_frames > NS_WARMUP_FRAMES;
            if !fresh {
                self.ns_mix = 0.0;
            }
            let step = 1.0 / self.frame as f32;
            // Menunggu pertukaran suppressor: turun ke suara asli.
            let target = if self.ns_fade_out { 0.0 } else { strength };
            for (s, &n) in self.work.iter_mut().zip(self.ns_out.iter()) {
                let d = self.ns_dry.process(*s);
                if !fresh {
                    *s = d;
                    continue;
                }
                if self.ns_mix < target {
                    self.ns_mix = (self.ns_mix + step).min(target);
                } else if self.ns_mix > target {
                    self.ns_mix = (self.ns_mix - step).max(target);
                }
                *s = d + (n - d) * self.ns_mix;
            }
        }

        // Gate, EQ, kompresor, limiter.
        let any_eq = self.eq.iter().any(|b| !b.is_identity());
        for (i, s) in self.work.iter_mut().enumerate() {
            let mut x = self.gate.process(&cfg.gate, *s);
            if any_eq {
                if i % SMOOTH_BLOCK == 0 {
                    for b in self.eq.iter_mut() {
                        b.smooth(self.smooth_t);
                    }
                }
                for b in self.eq.iter_mut() {
                    if !b.is_identity() {
                        x = b.process(x);
                    }
                }
            }
            x = self.compressor.process(&cfg.compressor, x);
            *s = self.limiter.process(&cfg.limiter, x);
        }
        vad
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::BandParams;

    const SR: u32 = 48_000;

    fn sine(freq: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * core::f32::consts::PI * freq * i as f32 / SR as f32).sin())
            .collect()
    }

    fn proc_no_ns() -> Processor {
        Processor::with_suppressor(SR, None).unwrap()
    }

    #[test]
    fn rejects_bad_sample_rates() {
        assert!(Processor::new(0, NsProfile::Hemat).is_err());
        assert!(Processor::new(7_999, NsProfile::Hemat).is_err());
        assert!(Processor::new(384_000, NsProfile::Hemat).is_err());
        assert!(Processor::new(8_000, NsProfile::Hemat).is_ok());
        assert!(Processor::new(192_000, NsProfile::Hemat).is_ok());
    }

    #[test]
    fn bypass_is_bit_exact_delay() {
        let mut p = proc_no_ns();
        assert!(!p.effects_enabled());
        let input = sine(440.0, 0.7, 9_600);
        let mut buf = input.clone();
        p.process(&mut buf);
        let d = p.latency();
        for i in d..buf.len() {
            assert_eq!(buf[i], input[i - d]);
        }
        for &v in &buf[..d] {
            assert_eq!(v, 0.0);
        }
    }

    #[test]
    fn default_params_enabled_are_transparent() {
        let mut p = proc_no_ns();
        p.set_effects_enabled(true);
        let input = sine(1000.0, 0.5, 48_000);
        let mut buf = input.clone();
        p.process(&mut buf);
        let d = p.latency();
        for i in (d + 4800)..buf.len() {
            assert!((buf[i] - input[i - d]).abs() < 1e-5, "{i}");
        }
    }

    #[test]
    fn odd_buffer_sizes_match_whole_buffer() {
        let input = sine(300.0, 0.5, 20_000);
        let mut params = ChainParams::default();
        params.gain_db = 3.0;
        params.eq[0] = BandParams {
            kind: BandKind::Peak,
            freq_hz: 2000.0,
            gain_db: 4.0,
            q: 1.0,
        };
        let mut a = proc_no_ns();
        a.set_params(&params);
        a.set_effects_enabled(true);
        let mut whole = input.clone();
        a.process(&mut whole);

        let mut b = proc_no_ns();
        b.set_params(&params);
        b.set_effects_enabled(true);
        let mut chunked = input.clone();
        let sizes = [1usize, 7, 480, 0, 13, 1024, 3, 960, 479, 481];
        let mut pos = 0;
        let mut k = 0;
        while pos < chunked.len() {
            let n = sizes[k % sizes.len()].min(chunked.len() - pos);
            b.process(&mut chunked[pos..pos + n]);
            pos += n;
            k += 1;
        }
        assert_eq!(whole, chunked);
    }

    #[test]
    fn nan_and_inf_input_never_leak() {
        let mut p = Processor::new(SR, NsProfile::Hemat).unwrap();
        let mut params = ChainParams::default();
        params.noise.enabled = true;
        params.gate.enabled = true;
        params.compressor.enabled = true;
        params.eq[0] = BandParams {
            kind: BandKind::Peak,
            freq_hz: 1000.0,
            gain_db: 12.0,
            q: 2.0,
        };
        p.set_params(&params);
        p.set_effects_enabled(true);
        let mut buf = sine(500.0, 0.5, 4800);
        for (i, v) in buf.iter_mut().enumerate() {
            match i % 97 {
                0 => *v = f32::NAN,
                1 => *v = f32::INFINITY,
                2 => *v = f32::NEG_INFINITY,
                3 => *v = 1.0e30,
                4 => *v = f32::MIN_POSITIVE / 4.0,
                _ => {}
            }
        }
        for _ in 0..10 {
            let mut b = buf.clone();
            p.process(&mut b);
            assert!(b.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        }
    }

    #[test]
    fn reset_flushes_previous_session_audio() {
        let mut p = Processor::new(SR, NsProfile::Hemat).unwrap();
        let mut params = ChainParams::default();
        params.noise.enabled = true;
        p.set_params(&params);
        p.set_effects_enabled(true);
        let mut loud = sine(500.0, 0.8, 4800);
        p.process(&mut loud);
        // Stream baru: hanya keheningan yang masuk; tidak boleh ada sisa sesi lama.
        p.reset();
        let mut silent = vec![0.0f32; 4800];
        p.process(&mut silent);
        let peak = silent.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 1.0e-3, "sisa audio sesi sebelumnya: {peak}");
    }

    #[test]
    fn reenable_effects_does_not_replay_old_audio() {
        let mut p = Processor::new(SR, NsProfile::Hemat).unwrap();
        let mut params = ChainParams::default();
        params.noise.enabled = true;
        p.set_params(&params);
        p.set_effects_enabled(true);
        let mut loud = sine(500.0, 0.8, 4800);
        p.process(&mut loud);
        // Efek mati di tengah stream, lalu hening, lalu efek dinyalakan lagi.
        p.set_effects_enabled(false);
        let mut silent = vec![0.0f32; 4800];
        p.process(&mut silent);
        p.set_effects_enabled(true);
        let mut silent = vec![0.0f32; 4800];
        p.process(&mut silent);
        let peak = silent.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak < 1.0e-3, "audio lama terputar ulang: {peak}");
    }

    #[test]
    fn toggle_effects_is_click_free() {
        let mut p = proc_no_ns();
        let mut params = ChainParams::default();
        params.gain_db = 6.0;
        p.set_params(&params);
        let input = sine(200.0, 0.2, 48_000);
        let mut buf = input.clone();
        let mut max_jump = 0.0f32;
        let mut prev = 0.0f32;
        for (k, chunk) in buf.chunks_mut(480).enumerate() {
            if k % 10 == 5 {
                let e = p.effects_enabled();
                p.set_effects_enabled(!e);
            }
            p.process(chunk);
            for &v in chunk.iter() {
                max_jump = max_jump.max((v - prev).abs());
                prev = v;
            }
        }
        // Lompatan maksimum sinus 200 Hz amplitudo 0,4: 2*pi*200/48000*0,4.
        let natural = 2.0 * core::f32::consts::PI * 200.0 / 48_000.0 * 0.4;
        assert!(max_jump < natural * 1.5, "lompatan {max_jump} > {natural}");
    }

    #[test]
    fn parameter_change_is_smooth() {
        let mut p = proc_no_ns();
        p.set_effects_enabled(true);
        let input = sine(1000.0, 0.3, 48_000);
        let mut buf = input.clone();
        let mut prev = 0.0f32;
        let mut max_jump = 0.0f32;
        for (k, chunk) in buf.chunks_mut(480).enumerate() {
            let mut params = ChainParams::default();
            params.gain_db = if (k / 10) % 2 == 0 { -12.0 } else { 6.0 };
            params.eq[0] = BandParams {
                kind: BandKind::Peak,
                freq_hz: 1000.0,
                gain_db: if (k / 10) % 2 == 0 { -12.0 } else { 6.0 },
                q: 1.0,
            };
            p.set_params(&params);
            p.process(chunk);
            for &v in chunk.iter() {
                max_jump = max_jump.max((v - prev).abs());
                prev = v;
            }
        }
        // Amplitudo tertinggi ~0,3 * 2 * 2 = 1,2 -> dibatasi limiter 0,89.
        let natural = 2.0 * core::f32::consts::PI * 1000.0 / 48_000.0 * 0.9;
        assert!(max_jump < natural * 1.2, "lompatan {max_jump}");
    }

    #[test]
    fn rejects_compiled_params_for_other_rate() {
        let mut p = proc_no_ns();
        let c = CompiledParams::compile(&ChainParams::default(), 44_100);
        assert!(!p.apply_compiled(&c));
    }

    #[test]
    fn latency_is_under_budget() {
        let p = Processor::new(SR, NsProfile::Hemat).unwrap();
        // Target PLAN.md: latensi tambahan < 30 ms.
        let ms = p.latency() as f32 * 1000.0 / SR as f32;
        assert!(ms < 30.0, "latensi {ms} ms");
    }

    #[test]
    fn meters_report_levels() {
        let mut p = proc_no_ns();
        let mut buf = sine(1000.0, 0.5, 4800);
        p.process(&mut buf);
        let m = p.meter_snapshot();
        assert!((m.in_peak - 0.5).abs() < 0.01);
        assert_eq!(m.frames, 10);
        assert_eq!(m.faults, 0);
    }
}
