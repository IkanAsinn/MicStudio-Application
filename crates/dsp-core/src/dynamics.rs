//! Blok dinamika: gate, kompresor, dan limiter.
//!
//! Tiap blok punya `*Config` (dihitung di luar jalur audio dari parameter
//! manusia) dan state runtime. Semua `process` bebas alokasi dan panic.

use crate::params::{CompressorParams, GateParams, LimiterParams};
use crate::util::{db_to_lin, flush_denormal, lin_to_db, time_coef};

// ---------------------------------------------------------------- Gate ----

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateConfig {
    pub enabled: bool,
    open_lin: f32,
    close_lin: f32,
    attack_coef: f32,
    release_coef: f32,
    hold_samples: u32,
    floor_lin: f32,
    detector_decay: f32,
}

impl GateConfig {
    pub fn new(p: &GateParams, sample_rate: f32) -> Self {
        let open_db = p.threshold_db;
        let close_db = p.threshold_db - p.hysteresis_db;
        Self {
            enabled: p.enabled,
            open_lin: db_to_lin(open_db),
            close_lin: db_to_lin(close_db),
            attack_coef: time_coef(p.attack_ms, sample_rate),
            release_coef: time_coef(p.release_ms, sample_rate),
            hold_samples: (p.hold_ms * 0.001 * sample_rate).clamp(0.0, 1.0e7) as u32,
            floor_lin: db_to_lin(p.range_db),
            // Detektor puncak dengan peluruhan 10 ms: cukup cepat untuk
            // menutup setelah kata selesai, cukup lambat agar tidak bergetar
            // di dalam satu periode suara rendah.
            detector_decay: time_coef(10.0, sample_rate),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Gate {
    env: f32,
    gain: f32,
    open: bool,
    hold_left: u32,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            env: 0.0,
            gain: 1.0,
            open: true,
            hold_left: 0,
        }
    }
}

impl Gate {
    #[inline]
    pub fn process(&mut self, cfg: &GateConfig, x: f32) -> f32 {
        let a = x.abs();
        self.env = if a > self.env {
            a
        } else {
            flush_denormal(self.env * cfg.detector_decay)
        };

        let target = if !cfg.enabled {
            self.open = true;
            1.0
        } else {
            if self.env >= cfg.open_lin {
                self.open = true;
                self.hold_left = cfg.hold_samples;
            } else if self.open && self.env < cfg.close_lin {
                if self.hold_left > 0 {
                    self.hold_left -= 1;
                } else {
                    self.open = false;
                }
            }
            if self.open {
                1.0
            } else {
                cfg.floor_lin
            }
        };
        let coef = if target > self.gain {
            cfg.attack_coef
        } else {
            cfg.release_coef
        };
        self.gain = target + (self.gain - target) * coef;
        x * self.gain
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ---------------------------------------------------------- Compressor ----

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorConfig {
    pub enabled: bool,
    threshold_db: f32,
    slope: f32,
    knee_db: f32,
    attack_coef: f32,
    release_coef: f32,
    makeup_lin: f32,
}

impl CompressorConfig {
    pub fn new(p: &CompressorParams, sample_rate: f32) -> Self {
        Self {
            enabled: p.enabled,
            threshold_db: p.threshold_db,
            slope: 1.0 - 1.0 / p.ratio.max(1.0),
            knee_db: p.knee_db.max(0.0),
            attack_coef: time_coef(p.attack_ms, sample_rate),
            release_coef: time_coef(p.release_ms, sample_rate),
            makeup_lin: if p.enabled {
                db_to_lin(p.makeup_db)
            } else {
                1.0
            },
        }
    }

    /// Reduksi gain statis (dB, >= 0) untuk level masukan `level_db`.
    #[inline]
    pub fn static_reduction_db(&self, level_db: f32) -> f32 {
        let over = level_db - self.threshold_db;
        let half = self.knee_db * 0.5;
        if self.knee_db > 0.0 && over > -half && over < half {
            let t = over + half;
            self.slope * t * t / (2.0 * self.knee_db)
        } else if over >= half {
            self.slope * over
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Compressor {
    reduction_db: f32,
    makeup: f32,
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            reduction_db: 0.0,
            makeup: 1.0,
        }
    }
}

impl Compressor {
    #[inline]
    pub fn process(&mut self, cfg: &CompressorConfig, x: f32) -> f32 {
        let target = if cfg.enabled {
            cfg.static_reduction_db(lin_to_db(x.abs()))
        } else {
            0.0
        };
        let coef = if target > self.reduction_db {
            cfg.attack_coef
        } else {
            cfg.release_coef
        };
        self.reduction_db = flush_denormal(target + (self.reduction_db - target) * coef);
        // Makeup dihaluskan ~10 ms agar perubahan preset tidak berbunyi klik.
        self.makeup += (cfg.makeup_lin - self.makeup) * 0.002;
        if self.reduction_db < 1.0e-4 {
            x * self.makeup
        } else {
            x * db_to_lin(-self.reduction_db) * self.makeup
        }
    }

    pub fn reduction_db(&self) -> f32 {
        self.reduction_db
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

// ------------------------------------------------------------- Limiter ----

/// Kapasitas lookahead maksimum (sampel). 1 ms pada 192 kHz = 192.
pub const LIMITER_MAX_LOOKAHEAD: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimiterConfig {
    pub enabled: bool,
    ceiling_lin: f32,
    release_coef: f32,
}

impl LimiterConfig {
    pub fn new(p: &LimiterParams, sample_rate: f32) -> Self {
        Self {
            enabled: p.enabled,
            ceiling_lin: db_to_lin(p.ceiling_db).min(1.0),
            release_coef: time_coef(p.release_ms, sample_rate),
        }
    }

    /// Batas keras keluaran: ceiling bila limiter aktif, 0 dBFS bila mati.
    pub fn hard_limit(&self) -> f32 {
        if self.enabled {
            self.ceiling_lin
        } else {
            1.0
        }
    }
}

/// Limiter puncak dengan lookahead: min-hold sepanjang L sampel, release
/// one-pole, lalu rata-rata kotak L sampel; audio ditunda L-1 sampel. Dengan
/// susunan ini gain yang dipakai pada sampel puncak tidak pernah lebih besar
/// dari gain yang dibutuhkan, sehingga tidak ada overshoot. Clamp keras di
/// akhir tetap dipasang sebagai jaring pengaman.
#[derive(Debug, Clone)]
pub struct Limiter {
    look: usize,
    // Antrean min monoton (indeks, nilai) dalam ring buffer.
    dq_idx: [u64; LIMITER_MAX_LOOKAHEAD],
    dq_val: [f32; LIMITER_MAX_LOOKAHEAD],
    dq_head: usize,
    dq_len: usize,
    n: u64,
    env: f32,
    box_buf: [f32; LIMITER_MAX_LOOKAHEAD],
    box_sum: f64,
    box_pos: usize,
    delay: [f32; LIMITER_MAX_LOOKAHEAD],
    delay_pos: usize,
    last_gain: f32,
}

impl Limiter {
    /// `lookahead` dibatasi ke [1, LIMITER_MAX_LOOKAHEAD].
    pub fn new(lookahead: usize) -> Self {
        let look = lookahead.clamp(1, LIMITER_MAX_LOOKAHEAD);
        let mut l = Self {
            look,
            dq_idx: [0; LIMITER_MAX_LOOKAHEAD],
            dq_val: [1.0; LIMITER_MAX_LOOKAHEAD],
            dq_head: 0,
            dq_len: 0,
            n: 0,
            env: 1.0,
            box_buf: [1.0; LIMITER_MAX_LOOKAHEAD],
            box_sum: look as f64,
            box_pos: 0,
            delay: [0.0; LIMITER_MAX_LOOKAHEAD],
            delay_pos: 0,
            last_gain: 1.0,
        };
        l.reset();
        l
    }

    /// Latensi yang ditambahkan limiter (sampel).
    pub fn latency(&self) -> usize {
        self.look - 1
    }

    pub fn reset(&mut self) {
        self.dq_head = 0;
        self.dq_len = 0;
        self.n = 0;
        self.env = 1.0;
        self.box_buf = [1.0; LIMITER_MAX_LOOKAHEAD];
        self.box_sum = self.look as f64;
        self.box_pos = 0;
        self.delay = [0.0; LIMITER_MAX_LOOKAHEAD];
        self.delay_pos = 0;
        self.last_gain = 1.0;
    }

    pub fn gain(&self) -> f32 {
        self.last_gain
    }

    #[inline]
    pub fn process(&mut self, cfg: &LimiterConfig, x: f32) -> f32 {
        let cap = LIMITER_MAX_LOOKAHEAD;
        let a = x.abs();
        let req = if cfg.enabled && a > cfg.ceiling_lin {
            cfg.ceiling_lin / a
        } else {
            1.0
        };

        // Antrean min monoton atas jendela [n-L+1, n].
        while self.dq_len > 0 {
            let back = (self.dq_head + self.dq_len - 1) % cap;
            if self.dq_val[back] >= req {
                self.dq_len -= 1;
            } else {
                break;
            }
        }
        let slot = (self.dq_head + self.dq_len) % cap;
        self.dq_idx[slot] = self.n;
        self.dq_val[slot] = req;
        self.dq_len += 1;
        let window_start = (self.n + 1).saturating_sub(self.look as u64);
        while self.dq_len > 0 && self.dq_idx[self.dq_head] < window_start {
            self.dq_head = (self.dq_head + 1) % cap;
            self.dq_len -= 1;
        }
        let gmin = if self.dq_len > 0 {
            self.dq_val[self.dq_head]
        } else {
            1.0
        };
        self.n = self.n.wrapping_add(1);

        self.env = if gmin < self.env {
            gmin
        } else {
            gmin + (self.env - gmin) * cfg.release_coef
        };

        // Rata-rata kotak sepanjang L.
        let old = self.box_buf[self.box_pos];
        self.box_buf[self.box_pos] = self.env;
        self.box_sum += self.env as f64 - old as f64;
        self.box_pos += 1;
        if self.box_pos >= self.look {
            self.box_pos = 0;
            // Hitung ulang jumlah untuk mencegah drift pembulatan.
            self.box_sum = self.box_buf[..self.look].iter().map(|&v| v as f64).sum();
        }
        let g = (self.box_sum / self.look as f64) as f32;

        // Tunda audio L-1 sampel.
        let delayed = if self.look == 1 {
            x
        } else {
            let d = self.delay[self.delay_pos];
            self.delay[self.delay_pos] = x;
            self.delay_pos += 1;
            if self.delay_pos >= self.look - 1 {
                self.delay_pos = 0;
            }
            d
        };
        self.last_gain = g;
        let lim = cfg.hard_limit();
        (delayed * g).clamp(-lim, lim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SR: f32 = 48_000.0;

    fn sine(freq: f32, amp: f32, n: usize) -> impl Iterator<Item = f32> {
        (0..n).map(move |i| amp * (2.0 * core::f32::consts::PI * freq * i as f32 / SR).sin())
    }

    #[test]
    fn gate_closes_on_quiet_and_opens_on_loud() {
        let p = GateParams {
            enabled: true,
            threshold_db: -40.0,
            ..Default::default()
        };
        let cfg = GateConfig::new(&p, SR);
        let mut g = Gate::default();
        // Sinyal pelan (-60 dB) selama 1 detik: gate harus tertutup.
        let mut last = 0.0;
        for x in sine(200.0, 0.001, 48_000) {
            last = g.process(&cfg, x);
        }
        assert!(!g.is_open());
        assert!(g.gain() < db_to_lin(-40.0));
        assert!(last.abs() < 1e-5);
        // Sinyal keras: gate terbuka cepat.
        for x in sine(200.0, 0.3, 4_800) {
            g.process(&cfg, x);
        }
        assert!(g.is_open());
        assert!(g.gain() > 0.99);
    }

    #[test]
    fn gate_hysteresis_prevents_chatter() {
        let p = GateParams {
            enabled: true,
            threshold_db: -30.0,
            hysteresis_db: 6.0,
            hold_ms: 0.0,
            ..Default::default()
        };
        let cfg = GateConfig::new(&p, SR);
        let mut g = Gate::default();
        for x in sine(300.0, 0.1, 4800) {
            g.process(&cfg, x);
        }
        assert!(g.is_open());
        // -33 dB: di bawah ambang buka (-30) tetapi di atas ambang tutup (-36).
        for x in sine(300.0, db_to_lin(-33.0), 48_000) {
            g.process(&cfg, x);
        }
        assert!(g.is_open(), "hysteresis harus menahan gate tetap terbuka");
    }

    #[test]
    fn gate_disabled_is_unity() {
        let cfg = GateConfig::new(&GateParams::default(), SR);
        let mut g = Gate::default();
        for x in sine(100.0, 0.0001, 10_000) {
            let y = g.process(&cfg, x);
            assert!((y - x).abs() < 1e-9);
        }
    }

    #[test]
    fn compressor_static_curve() {
        let p = CompressorParams {
            enabled: true,
            threshold_db: -20.0,
            ratio: 4.0,
            knee_db: 0.0,
            ..Default::default()
        };
        let cfg = CompressorConfig::new(&p, SR);
        assert_eq!(cfg.static_reduction_db(-30.0), 0.0);
        // 8 dB di atas ambang dengan rasio 4:1 => reduksi 6 dB.
        assert!((cfg.static_reduction_db(-12.0) - 6.0).abs() < 1e-4);
        let soft = CompressorConfig::new(&CompressorParams { knee_db: 6.0, ..p }, SR);
        // Knee halus: kontinu dan monoton.
        let mut prev = 0.0;
        for i in 0..400 {
            let l = -40.0 + i as f32 * 0.1;
            let r = soft.static_reduction_db(l);
            assert!(r >= prev - 1e-6);
            prev = r;
        }
    }

    #[test]
    fn compressor_reduces_loud_signal() {
        let p = CompressorParams {
            enabled: true,
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 1.0,
            ..Default::default()
        };
        let cfg = CompressorConfig::new(&p, SR);
        let mut c = Compressor::default();
        let mut peak = 0.0f32;
        for (i, x) in sine(1000.0, 0.9, 48_000).enumerate() {
            let y = c.process(&cfg, x);
            if i > 24_000 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 0.5, "peak {peak}");
    }

    #[test]
    fn limiter_never_exceeds_ceiling() {
        let p = LimiterParams {
            enabled: true,
            ceiling_db: -1.0,
            release_ms: 50.0,
        };
        let cfg = LimiterConfig::new(&p, SR);
        let ceiling = db_to_lin(-1.0);
        let mut l = Limiter::new(48);
        let mut seed = 12345u32;
        for i in 0..96_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
            let x = if i % 9000 < 50 {
                3.5 * noise.signum()
            } else {
                noise * 0.8
            };
            let y = l.process(&cfg, x);
            assert!(y.abs() <= ceiling + 1e-6, "{i}: {y}");
        }
    }

    #[test]
    fn limiter_transparent_below_ceiling() {
        let cfg = LimiterConfig::new(&LimiterParams::default(), SR);
        let mut l = Limiter::new(48);
        let input: Vec<f32> = sine(440.0, 0.5, 2000).collect();
        let out: Vec<f32> = input.iter().map(|&x| l.process(&cfg, x)).collect();
        let d = l.latency();
        for i in d..2000 {
            assert!((out[i] - input[i - d]).abs() < 1e-6);
        }
    }

    #[test]
    fn limiter_lookahead_one_is_valid() {
        let cfg = LimiterConfig::new(&LimiterParams::default(), SR);
        let mut l = Limiter::new(0);
        assert_eq!(l.latency(), 0);
        assert!(l.process(&cfg, 2.0) <= db_to_lin(-1.0) + 1e-6);
    }
}
