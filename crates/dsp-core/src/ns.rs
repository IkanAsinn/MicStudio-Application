//! Noise suppression modular.
//!
//! [`NoiseSuppressor`] memisahkan rantai dari model yang dipakai, sehingga
//! RNNoise (profil Hemat) dan model lain (profil Kualitas) bisa ditukar tanpa
//! mengubah rantai. Semua implementasi wajib: alokasi hanya saat `new`,
//! `process_frame` bebas alokasi, lock, dan panic.

/// Antarmuka model noise suppression berbasis frame.
pub trait NoiseSuppressor: Send {
    /// Nama singkat untuk log/diagnostik.
    fn name(&self) -> &'static str;
    /// Sample rate yang didukung.
    fn sample_rate(&self) -> u32;
    /// Ukuran frame (sampel) yang diharapkan `process_frame`.
    fn frame_size(&self) -> usize;
    /// Tunda keluaran relatif terhadap masukan (sampel). Jalur suara asli
    /// ditunda sebesar ini agar campuran asli/hasil tidak menimbulkan comb.
    fn latency(&self) -> usize;
    /// Proses tepat satu frame. Masukan/keluaran float [-1, 1].
    /// Mengembalikan probabilitas suara (0..1) bila model menyediakannya.
    fn process_frame(&mut self, input: &[f32], output: &mut [f32]) -> f32;
    /// Kosongkan state internal.
    fn reset(&mut self);
}

/// Model netral (keluaran = masukan). Dipakai bila model tidak tersedia
/// atau sample rate tidak didukung, dan untuk tes.
pub struct PassthroughSuppressor {
    sample_rate: u32,
    frame: usize,
}

impl PassthroughSuppressor {
    pub fn new(sample_rate: u32, frame: usize) -> Self {
        Self { sample_rate, frame }
    }
}

impl NoiseSuppressor for PassthroughSuppressor {
    fn name(&self) -> &'static str {
        "passthrough"
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn frame_size(&self) -> usize {
        self.frame
    }
    fn latency(&self) -> usize {
        0
    }
    fn process_frame(&mut self, input: &[f32], output: &mut [f32]) -> f32 {
        let n = input.len().min(output.len());
        output[..n].copy_from_slice(&input[..n]);
        1.0
    }
    fn reset(&mut self) {}
}

/// Pilihan profil noise suppression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NsProfile {
    /// RNNoise: ringan.
    #[default]
    Hemat,
    /// DeepFilterNet3-LL (D57). [`create_suppressor`] tetap memberi RNNoise:
    /// bobot DFN dimuat pemanggil di thread kontrol lalu ditukar lewat
    /// [`crate::handoff::SuppressorSlot`] (D58).
    Kualitas,
}

/// Buat noise suppressor untuk profil dan sample rate. Mengembalikan `None`
/// bila tidak ada model yang cocok (rantai lalu melewati blok ini).
pub fn create_suppressor(profile: NsProfile, sample_rate: u32) -> Option<Box<dyn NoiseSuppressor>> {
    let _ = profile; // Kualitas mulai dengan RNNoise sampai model DFN siap (D58).
    #[cfg(feature = "rnnoise")]
    {
        if sample_rate == rnnoise::RNNOISE_SAMPLE_RATE {
            return Some(Box::new(rnnoise::RnnoiseSuppressor::new()));
        }
    }
    let _ = sample_rate;
    None
}

#[cfg(feature = "rnnoise")]
pub mod rnnoise {
    //! RNNoise lewat crate `nnnoiseless` (Rust murni).
    //!
    //! Catatan keamanan: memakai salinan `third_party/nnnoiseless` (D8).
    //! `nnnoiseless` 0.5 asli memakai `easyfft`, yang membuat rencana FFT
    //! thread-local (dengan alokasi) pada frame pertama di setiap thread;
    //! di `audiodg.exe` gagal alokasi berarti abort. Salinan ini membuat
    //! rencana dan buffer FFT saat `RnnoiseSuppressor::new`, sehingga semua
    //! frame bebas alokasi, juga di thread baru (tes `no_alloc`). Keluaran
    //! sama dengan crate asli (tes `rnnoise_vendored`).

    use super::NoiseSuppressor;
    use nnnoiseless::DenoiseState;

    pub const RNNOISE_SAMPLE_RATE: u32 = 48_000;
    pub const RNNOISE_FRAME: usize = DenoiseState::FRAME_SIZE;
    /// Tunda keluaran RNNoise (sampel), diukur oleh tes
    /// `rnnoise_latency_matches_constant`.
    pub const RNNOISE_LATENCY: usize = 480;

    const SCALE: f32 = 32_768.0;

    pub struct RnnoiseSuppressor {
        state: Box<DenoiseState<'static>>,
        inbuf: [f32; RNNOISE_FRAME],
        outbuf: [f32; RNNOISE_FRAME],
    }

    impl RnnoiseSuppressor {
        pub fn new() -> Self {
            Self {
                state: DenoiseState::new(),
                inbuf: [0.0; RNNOISE_FRAME],
                outbuf: [0.0; RNNOISE_FRAME],
            }
        }
    }

    impl Default for RnnoiseSuppressor {
        fn default() -> Self {
            Self::new()
        }
    }

    impl NoiseSuppressor for RnnoiseSuppressor {
        fn name(&self) -> &'static str {
            "rnnoise"
        }
        fn sample_rate(&self) -> u32 {
            RNNOISE_SAMPLE_RATE
        }
        fn frame_size(&self) -> usize {
            RNNOISE_FRAME
        }
        fn latency(&self) -> usize {
            RNNOISE_LATENCY
        }
        fn process_frame(&mut self, input: &[f32], output: &mut [f32]) -> f32 {
            if input.len() != RNNOISE_FRAME || output.len() != RNNOISE_FRAME {
                // Ukuran salah: lewati (fail-open), jangan panic.
                let n = input.len().min(output.len());
                output[..n].copy_from_slice(&input[..n]);
                return 0.0;
            }
            for (d, &s) in self.inbuf.iter_mut().zip(input) {
                *d = (s * SCALE).clamp(-SCALE, SCALE - 1.0);
            }
            let vad = self.state.process_frame(&mut self.outbuf, &self.inbuf);
            for (d, &s) in output.iter_mut().zip(self.outbuf.iter()) {
                let v = s / SCALE;
                *d = if v.is_finite() { v } else { 0.0 };
            }
            if vad.is_finite() {
                vad.clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
        fn reset(&mut self) {
            // Membuat ulang state butuh alokasi; reset dilakukan dengan
            // menyalurkan keheningan beberapa frame agar memori internal
            // meluruh tanpa alokasi. 8 frame (80 ms): 4 masih menyisakan
            // sekitar -57 dBFS (tes `reset_flushes_previous_session_audio`).
            let zero = [0.0f32; RNNOISE_FRAME];
            for _ in 0..8 {
                self.state.process_frame(&mut self.outbuf, &zero);
            }
        }
    }
}

#[cfg(feature = "dfn")]
pub mod deepfilter {
    //! DeepFilterNet3-LL (profil Kualitas) lewat crate `dfn` (D57). Model
    //! dibagi lewat `Arc`; state per stream dibuat di `new` (thread kontrol).

    use std::sync::Arc;

    use super::NoiseSuppressor;
    pub use dfn::{Model, Weights, WeightsError, MAX_BYTES as MAX_WEIGHT_BYTES};

    pub const DFN_SAMPLE_RATE: u32 = dfn::SAMPLE_RATE;
    pub const DFN_FRAME: usize = dfn::HOP;
    /// Tunda STFT (sampel); sama dengan RNNoise sehingga profil bisa ditukar
    /// tanpa mengubah latensi rantai.
    pub const DFN_LATENCY: usize = dfn::LATENCY;
    pub const DFN_NAME: &str = "deepfilternet3-ll";

    pub struct DfnSuppressor {
        d: dfn::Dfn,
    }

    impl DfnSuppressor {
        pub fn new(model: Arc<Model>) -> Self {
            Self {
                d: dfn::Dfn::new(model),
            }
        }
    }

    impl NoiseSuppressor for DfnSuppressor {
        fn name(&self) -> &'static str {
            DFN_NAME
        }
        fn sample_rate(&self) -> u32 {
            DFN_SAMPLE_RATE
        }
        fn frame_size(&self) -> usize {
            DFN_FRAME
        }
        fn latency(&self) -> usize {
            DFN_LATENCY
        }
        fn process_frame(&mut self, input: &[f32], output: &mut [f32]) -> f32 {
            if input.len() != DFN_FRAME || output.len() != DFN_FRAME {
                let n = input.len().min(output.len());
                output[..n].copy_from_slice(&input[..n]);
                return 0.0;
            }
            // `Dfn::process` sudah menyaring NaN/Inf masuk dan keluar.
            let lsnr = self.d.process(input, output);
            for v in output.iter_mut() {
                *v = v.clamp(-1.0, 1.0);
            }
            // SNR lokal (dB, sekitar -15..35) dipetakan ke 0..1 untuk meter.
            let p = (lsnr + 15.0) / 50.0;
            if p.is_finite() {
                p.clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
        fn reset(&mut self) {
            self.d.reset();
        }
    }
}

/// Delay line berukuran tetap untuk menyelaraskan jalur suara asli.
#[derive(Debug, Clone)]
pub struct DelayLine {
    buf: Vec<f32>,
    pos: usize,
}

impl DelayLine {
    /// Alokasi terjadi di sini (saat init), tidak saat proses.
    pub fn new(delay: usize) -> Self {
        Self {
            buf: vec![0.0; delay],
            pos: 0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.buf.is_empty() {
            return x;
        }
        let y = self.buf[self.pos];
        self.buf[self.pos] = x;
        self.pos += 1;
        if self.pos >= self.buf.len() {
            self.pos = 0;
        }
        y
    }

    pub fn delay(&self) -> usize {
        self.buf.len()
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_line_delays() {
        let mut d = DelayLine::new(3);
        let out: Vec<f32> = (1..=6).map(|i| d.process(i as f32)).collect();
        assert_eq!(out, vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        let mut z = DelayLine::new(0);
        assert_eq!(z.process(5.0), 5.0);
    }

    #[test]
    fn passthrough_copies() {
        let mut p = PassthroughSuppressor::new(48_000, 4);
        let mut out = [0.0; 4];
        p.process_frame(&[1.0, 2.0, 3.0, 4.0], &mut out);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn no_model_for_unsupported_rate() {
        assert!(create_suppressor(NsProfile::Hemat, 44_100).is_none());
    }

    #[cfg(feature = "rnnoise")]
    #[test]
    fn rnnoise_latency_matches_constant() {
        use rnnoise::*;
        // Ukur tunda dengan korelasi silang sinyal mirip suara (sinus
        // termodulasi) yang lolos RNNoise.
        let mut ns = RnnoiseSuppressor::new();
        let n_frames = 200;
        let total = n_frames * RNNOISE_FRAME;
        let input: Vec<f32> = (0..total)
            .map(|i| {
                // Chirp 500 Hz -> 4 kHz berulang tiap 0,5 s: tidak periodik di
                // dalam rentang pencarian, jadi puncak korelasi unik.
                let t = (i % 24_000) as f32 / 48_000.0;
                let phase = 2.0 * core::f32::consts::PI * (500.0 * t + 3500.0 * t * t);
                0.3 * phase.sin()
            })
            .collect();
        let mut output = vec![0.0f32; total];
        for f in 0..n_frames {
            let r = f * RNNOISE_FRAME..(f + 1) * RNNOISE_FRAME;
            ns.process_frame(&input[r.clone()], &mut output[r]);
        }
        let start = 50 * RNNOISE_FRAME;
        let len = 100 * RNNOISE_FRAME;
        let mut best = (0usize, f64::MIN);
        for lag in 0..1200 {
            let mut acc = 0.0f64;
            for i in start..start + len {
                acc += input[i] as f64 * output[i + lag] as f64;
            }
            if acc > best.1 {
                best = (lag, acc);
            }
        }
        // Toleransi 1 sampel untuk sisa pergeseran fase.
        assert!(
            best.0.abs_diff(RNNOISE_LATENCY) <= 1,
            "tunda terukur {}",
            best.0
        );
    }

    #[cfg(feature = "rnnoise")]
    #[test]
    fn rnnoise_reduces_white_noise() {
        use rnnoise::*;
        let mut ns = RnnoiseSuppressor::new();
        let mut seed = 1u32;
        let mut e_in = 0.0f64;
        let mut e_out = 0.0f64;
        for f in 0..300 {
            let mut inp = [0.0f32; RNNOISE_FRAME];
            for v in inp.iter_mut() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *v = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.05;
            }
            let mut out = [0.0f32; RNNOISE_FRAME];
            ns.process_frame(&inp, &mut out);
            if f > 100 {
                e_in += inp.iter().map(|&x| (x * x) as f64).sum::<f64>();
                e_out += out.iter().map(|&x| (x * x) as f64).sum::<f64>();
            }
        }
        let red_db = 10.0 * (e_in / e_out.max(1e-30)).log10();
        assert!(red_db > 5.0, "reduksi noise hanya {red_db:.1} dB");
    }

    #[cfg(feature = "rnnoise")]
    #[test]
    fn rnnoise_wrong_size_is_failopen() {
        let mut ns = rnnoise::RnnoiseSuppressor::new();
        let mut out = [0.0f32; 10];
        ns.process_frame(&[0.5; 10], &mut out);
        assert_eq!(out, [0.5; 10]);
    }
}
