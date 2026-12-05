//! Inferensi DeepFilterNet3 low-latency (DFN3-LL) untuk profil Kualitas
//! (D56, D57, D58). Dipakai `dsp-core` lewat fitur `dfn`.
//!
//! Port langsung dari runtime resmi `libDF` (DeepFilterNet v0.5.6, MIT/Apache-
//! 2.0, Hendrik Schröter): STFT 960/480 dengan jendela Vorbis, fitur ERB 32
//! pita dan spektrum kompleks 96 bin dengan normalisasi eksponensial, encoder,
//! decoder mask ERB, decoder deep filtering orde 5, dan ambang SNR lokal
//! (`-15`/`35` dB, sama dengan bawaan alat `deep-filter`). Graf jaringan ditulis
//! tangan dari ONNX model `DeepFilterNet3_ll_onnx` (lihat `tools/dfn-export`).
//!
//! Latensi 480 sampel (10 ms, sama dengan RNNoise): lookahead model 0.
//! [`Model`] (bobot siap pakai, hanya-baca) dibuat sekali dan dibagi lewat
//! `Arc` oleh semua [`Dfn`] (state per stream). Setelah [`Dfn::new`],
//! [`Dfn::process`] tidak mengalokasi memori.

#![allow(clippy::needless_range_loop)] // kernel numerik memakai indeks eksplisit

#[doc(hidden)]
pub mod nn;
mod weights;

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

#[doc(hidden)]
pub use weights::synthetic as synthetic_weights;
pub use weights::{Weights, WeightsError, MAX_BYTES};

use nn::{History, Kernels, Mat};

/// Presisi penyimpanan matriks GRU (sekitar 97% bobot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    /// Sama persis dengan bobot asli.
    F32,
    /// Separuh memori dan lalu lintas memori; galat bobot relatif <= 2^-11.
    F16,
    /// Seperempat memori; int8 simetris dengan skala per baris.
    I8,
}

const GRUS: [&str; 6] = [
    "enc.gru0", "erb.gru0", "erb.gru1", "df.gru0", "df.gru1", "df.gru2",
];

pub const SAMPLE_RATE: u32 = 48_000;
pub const HOP: usize = 480;
pub const FFT: usize = 960;
/// Latensi algoritmik (sampel): tunda STFT, tanpa lookahead.
pub const LATENCY: usize = FFT - HOP;
const NF: usize = FFT / 2 + 1;
const NB_ERB: usize = 32;
const NB_DF: usize = 96;
const DF_ORDER: usize = 5;
const CH: usize = 64;
const H: usize = 512;
const MIN_ERB_FREQS: usize = 2;
/// `calc_norm_alpha(48000, 480, tau 1)` di libDF: exp(-0.01) dibulatkan 3 desimal.
const ALPHA: f32 = 0.99;
const LSNR_MIN: f32 = -15.0;
const MAX_DB_ERB: f32 = 35.0;
const MAX_DB_DF: f32 = 35.0;
/// Batas redaman bawaan `deep-filter` (100 dB): campur sinyal asli 1e-5.
const ATTEN_LIM: f32 = 1e-5;
/// Beta post-filter bawaan (sama dengan `deep-filter --pf`); dipilih pemilik
/// repo lewat uji dengar buta (D57).
pub const POST_FILTER_BETA: f32 = 0.02;

fn freq2erb(f: f32) -> f32 {
    9.265 * (f / (24.7 * 9.265)).ln_1p()
}
fn erb2freq(e: f32) -> f32 {
    24.7 * 9.265 * ((e / 9.265).exp() - 1.0)
}

/// Lebar pita ERB dalam bin (port `erb_fb` libDF).
fn erb_widths() -> [usize; NB_ERB] {
    let freq_width = SAMPLE_RATE as f32 / FFT as f32;
    let lo = freq2erb(0.0);
    let hi = freq2erb((SAMPLE_RATE / 2) as f32);
    let step = (hi - lo) / NB_ERB as f32;
    let mut erb = [0usize; NB_ERB];
    let (mut prev, mut over) = (0i32, 0i32);
    for i in 1..=NB_ERB {
        let fb = (erb2freq(lo + i as f32 * step) / freq_width).round() as i32;
        let mut nb = fb - prev - over;
        if nb < MIN_ERB_FREQS as i32 {
            over = MIN_ERB_FREQS as i32 - nb;
            nb = MIN_ERB_FREQS as i32;
        } else {
            over = 0;
        }
        erb[i - 1] = nb as usize;
        prev = fb;
    }
    erb[NB_ERB - 1] += 1;
    let sum: usize = erb.iter().sum();
    erb[NB_ERB - 1] -= sum - NF;
    erb
}

/// Keadaan DFN3-LL satu kanal.
pub struct Dfn {
    /// Waktu kumulatif (detik): encoder, decoder ERB, decoder DF, total.
    #[cfg(feature = "profile")]
    pub timings: [f64; 4],
    /// Rincian: fitur, konv encoder, emb+GRU encoder, GRU ERB, konv ERB, GRU DF, convp DF.
    #[cfg(feature = "profile")]
    pub detail: [f64; 7],
    #[cfg(feature = "profile")]
    lap: std::time::Instant,
    m: Arc<Model>,
    k: Kernels,
    /// Beta post-filter; 0 = mati.
    pf_beta: f32,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    window: [f32; FFT],
    erb: [usize; NB_ERB],
    analysis_mem: [f32; HOP],
    synthesis_mem: [f32; HOP],
    fft_in: Vec<f32>,
    fft_out: Vec<f32>,
    scratch_f: Vec<Complex32>,
    scratch_i: Vec<Complex32>,
    mean_norm: [f32; NB_ERB],
    unit_norm: [f32; NB_DF],
    /// Spektrum bising 5 bingkai terakhir (terlama di depan).
    spec_x: Vec<[Complex32; NF]>,
    spec: [Complex32; NF],
    enh: [Complex32; NF],
    // encoder
    erb_hist: History,
    spec_hist: History,
    e0_hist: History,
    e1_hist: History,
    e2_hist: History,
    c0_hist: History,
    enc_h: Vec<f32>,
    // decoder ERB
    erb_h0: Vec<f32>,
    erb_h1: Vec<f32>,
    t3_hist: History,
    m_hist: History,
    // decoder DF
    df_h: [Vec<f32>; 3],
    convp_hist: History,
    // buffer kerja
    feat_erb: [f32; NB_ERB],
    feat_spec: Vec<f32>,
    e0: Vec<f32>,
    e1: Vec<f32>,
    e2: Vec<f32>,
    e3: Vec<f32>,
    c0: Vec<f32>,
    c1: Vec<f32>,
    tmp: Vec<f32>,
    flat: Vec<f32>,
    emb: Vec<f32>,
    emb_enc: Vec<f32>,
    v512a: Vec<f32>,
    v512b: Vec<f32>,
    gx: Vec<f32>,
    gh: Vec<f32>,
    d8: Vec<f32>,
    d16: Vec<f32>,
    d32: Vec<f32>,
    a8: Vec<f32>,
    a16: Vec<f32>,
    a32: Vec<f32>,
    mask: [f32; NB_ERB],
    df_o: Vec<f32>,
    convp: Vec<f32>,
    convp2: Vec<f32>,
    coefs: Vec<f32>,
}

/// Bobot siap pakai, hanya-baca, dibagi antarstream lewat `Arc`. Matriks
/// GRU disimpan dalam [`Precision`] pilihan dan salinan f32-nya dilepas
/// (sekitar 37 MB untuk int8).
pub struct Model {
    w: Weights,
    precision: Precision,
    /// Matriks masukan dan rekuren GRU, urutan [`GRUS`].
    gru_w: Vec<Mat>,
    gru_r: Vec<Mat>,
}

impl Model {
    /// Apakah CPU punya AVX2/FMA/F16C. Tanpa itu model jauh di atas batas CPU
    /// profil Kualitas (D56) dan sebaiknya tidak dipakai.
    pub fn simd_available() -> bool {
        Kernels::detect().simd()
    }

    /// Bobot GRU int8 bila [`Model::simd_available`] (satu-satunya
    /// konfigurasi yang lolos gerbang CPU 10%), selain itu F32.
    pub fn new(w: Weights) -> Model {
        let p = if Model::simd_available() {
            Precision::I8
        } else {
            Precision::F32
        };
        Model::with_precision(w, p)
    }

    pub fn with_precision(mut w: Weights, precision: Precision) -> Model {
        let mut mat = |name: String| {
            let v = w.take(&name);
            match precision {
                Precision::F32 => Mat::F32(v),
                Precision::F16 => Mat::F16(v.iter().map(|&x| nn::f32_to_f16(x)).collect()),
                Precision::I8 => Mat::quantize_i8(&v, H),
            }
        };
        let gru_w = GRUS.iter().map(|g| mat(format!("{g}.w"))).collect();
        let gru_r = GRUS.iter().map(|g| mat(format!("{g}.r"))).collect();
        Model {
            w,
            precision,
            gru_w,
            gru_r,
        }
    }

    pub fn precision(&self) -> Precision {
        self.precision
    }
}

impl Dfn {
    pub fn new(m: Arc<Model>) -> Dfn {
        let mut planner = RealFftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(FFT);
        let inv = planner.plan_fft_inverse(FFT);
        let mut window = [0.0f32; FFT];
        let half = (FFT / 2) as f64;
        for (i, v) in window.iter_mut().enumerate() {
            let s = (0.5 * std::f64::consts::PI * (i as f64 + 0.5) / half).sin();
            *v = (0.5 * std::f64::consts::PI * s * s).sin() as f32;
        }
        let z = Complex32::new(0.0, 0.0);
        let mut d = Dfn {
            scratch_f: fwd.make_scratch_vec(),
            scratch_i: inv.make_scratch_vec(),
            fft_in: fwd.make_input_vec(),
            fft_out: inv.make_output_vec(),
            fwd,
            inv,
            m,
            #[cfg(feature = "profile")]
            timings: [0.0; 4],
            #[cfg(feature = "profile")]
            detail: [0.0; 7],
            #[cfg(feature = "profile")]
            lap: std::time::Instant::now(),
            k: Kernels::detect(),
            pf_beta: POST_FILTER_BETA,
            window,
            erb: erb_widths(),
            analysis_mem: [0.0; HOP],
            synthesis_mem: [0.0; HOP],
            mean_norm: [0.0; NB_ERB],
            unit_norm: [0.0; NB_DF],
            spec_x: vec![[z; NF]; DF_ORDER],
            spec: [z; NF],
            enh: [z; NF],
            erb_hist: History::new(3, NB_ERB),
            spec_hist: History::new(3, 2 * NB_DF),
            e0_hist: History::new(2, CH * 32),
            e1_hist: History::new(2, CH * 16),
            e2_hist: History::new(2, CH * 8),
            c0_hist: History::new(2, CH * NB_DF),
            enc_h: vec![0.0; H],
            erb_h0: vec![0.0; H],
            erb_h1: vec![0.0; H],
            t3_hist: History::new(2, CH * 8),
            m_hist: History::new(2, CH * 32),
            df_h: [vec![0.0; H], vec![0.0; H], vec![0.0; H]],
            convp_hist: History::new(5, CH * NB_DF),
            feat_erb: [0.0; NB_ERB],
            feat_spec: vec![0.0; 2 * NB_DF],
            e0: vec![0.0; CH * 32],
            e1: vec![0.0; CH * 16],
            e2: vec![0.0; CH * 8],
            e3: vec![0.0; CH * 8],
            c0: vec![0.0; CH * NB_DF],
            c1: vec![0.0; CH * 48],
            tmp: vec![0.0; CH * NB_DF],
            flat: vec![0.0; CH * 48],
            emb: vec![0.0; H],
            emb_enc: vec![0.0; H],
            v512a: vec![0.0; H],
            v512b: vec![0.0; H],
            gx: vec![0.0; 3 * H],
            gh: vec![0.0; 3 * H],
            d8: vec![0.0; CH * 8],
            d16: vec![0.0; CH * 16],
            d32: vec![0.0; CH * 32],
            a8: vec![0.0; CH * 8],
            a16: vec![0.0; CH * 16],
            a32: vec![0.0; CH * 32],
            mask: [0.0; NB_ERB],
            df_o: vec![0.0; NB_DF * 2 * DF_ORDER],
            convp: vec![0.0; 10 * NB_DF],
            convp2: vec![0.0; 10 * NB_DF],
            coefs: vec![0.0; NB_DF * 2 * DF_ORDER],
        };
        d.reset();
        d
    }

    pub fn precision(&self) -> Precision {
        self.m.precision
    }

    /// Atur beta post-filter (0 = mati), dibatasi 0..=1; NaN = mati.
    pub fn set_post_filter_beta(&mut self, beta: f32) {
        self.pf_beta = if beta.is_nan() {
            0.0
        } else {
            beta.clamp(0.0, 1.0)
        };
    }

    pub fn post_filter_beta(&self) -> f32 {
        self.pf_beta
    }

    /// Kembali ke keadaan awal (semua riwayat dan state GRU nol).
    pub fn reset(&mut self) {
        self.analysis_mem.fill(0.0);
        self.synthesis_mem.fill(0.0);
        for (i, s) in self.mean_norm.iter_mut().enumerate() {
            *s = -60.0 + i as f32 * (-90.0 - -60.0) / (NB_ERB - 1) as f32;
        }
        for (i, s) in self.unit_norm.iter_mut().enumerate() {
            *s = 0.001 + i as f32 * (0.0001 - 0.001) / (NB_DF - 1) as f32;
        }
        let z = Complex32::new(0.0, 0.0);
        for f in &mut self.spec_x {
            f.fill(z);
        }
        for h in [
            &mut self.erb_hist,
            &mut self.spec_hist,
            &mut self.e0_hist,
            &mut self.e1_hist,
            &mut self.e2_hist,
            &mut self.c0_hist,
            &mut self.t3_hist,
            &mut self.m_hist,
            &mut self.convp_hist,
        ] {
            h.reset();
        }
        for h in [&mut self.enc_h, &mut self.erb_h0, &mut self.erb_h1] {
            h.fill(0.0);
        }
        for h in &mut self.df_h {
            h.fill(0.0);
        }
    }

    /// Proses satu hop (480 sampel). Kembali SNR lokal perkiraan (dB).
    /// Masukan NaN/Inf dianggap 0; panjang salah membuat keluaran = masukan.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) -> f32 {
        if input.len() != HOP || output.len() != HOP {
            let n = input.len().min(output.len());
            output[..n].copy_from_slice(&input[..n]);
            return LSNR_MIN;
        }
        let mut x = [0.0f32; HOP];
        let mut e = 0.0f32;
        for (d, &s) in x.iter_mut().zip(input) {
            *d = if s.is_finite() { s } else { 0.0 };
            e += *d * *d;
        }
        // Seperti libDF, bingkai nyaris senyap dilewati (state jaringan tetap).
        // Bedanya: memori STFT dikosongkan, agar ekor overlap bingkai sebelum
        // senyap (mis. mic di-mute di tengah kata) tidak ikut keluar saat
        // suara kembali, mungkin lama kemudian.
        if e / (HOP as f32) < 1e-7 {
            output.fill(0.0);
            self.analysis_mem.fill(0.0);
            self.synthesis_mem.fill(0.0);
            return LSNR_MIN;
        }
        self.analysis(&x);
        self.spec_x.rotate_left(1);
        self.spec_x[DF_ORDER - 1] = self.spec;

        #[cfg(feature = "profile")]
        let t0 = std::time::Instant::now();
        let lsnr = self.encode();
        #[cfg(feature = "profile")]
        {
            self.timings[0] += t0.elapsed().as_secs_f64();
        }
        let (gains, zeros, df) = if lsnr < LSNR_MIN {
            (false, true, false)
        } else if lsnr > MAX_DB_ERB {
            (false, false, false)
        } else if lsnr > MAX_DB_DF {
            (true, false, false)
        } else {
            (true, false, true)
        };
        self.enh = self.spec;
        #[cfg(feature = "profile")]
        let t1 = std::time::Instant::now();
        if gains {
            self.erb_decode();
            let mut k = 0;
            for (b, &n) in self.erb.iter().enumerate() {
                for j in 0..n {
                    self.enh[k + j] *= self.mask[b];
                }
                k += n;
            }
        } else if zeros {
            self.enh.fill(Complex32::new(0.0, 0.0));
        }
        #[cfg(feature = "profile")]
        let t2 = std::time::Instant::now();
        #[cfg(feature = "profile")]
        {
            self.timings[1] += t1.elapsed().as_secs_f64();
        }
        if df {
            self.df_decode();
            #[cfg(feature = "profile")]
            {
                self.timings[2] += t2.elapsed().as_secs_f64();
            }
            for f in 0..NB_DF {
                let mut acc = Complex32::new(0.0, 0.0);
                for o in 0..DF_ORDER {
                    let c = Complex32::new(
                        self.coefs[f * 2 * DF_ORDER + 2 * o],
                        self.coefs[f * 2 * DF_ORDER + 2 * o + 1],
                    );
                    acc += self.spec_x[o][f] * c;
                }
                self.enh[f] = acc;
            }
        }
        let noisy = &self.spec_x[DF_ORDER - 1];
        // Post-filter libDF: hanya pada bingkai yang memakai mask ERB.
        if gains && self.pf_beta > 0.0 {
            post_filter(noisy, &mut self.enh, self.pf_beta);
        }
        for (e, n) in self.enh.iter_mut().zip(noisy) {
            *e = *e * (1.0 - ATTEN_LIM) + *n * ATTEN_LIM;
        }
        self.synthesis(output);
        for v in output.iter_mut() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        #[cfg(feature = "profile")]
        {
            self.timings[3] += t0.elapsed().as_secs_f64();
        }
        lsnr
    }

    fn analysis(&mut self, x: &[f32; HOP]) {
        for i in 0..HOP {
            self.fft_in[i] = self.analysis_mem[i] * self.window[i];
            self.fft_in[HOP + i] = x[i] * self.window[HOP + i];
        }
        self.analysis_mem.copy_from_slice(x);
        // Panjang buffer sudah benar dari rencana FFT; galat tidak mungkin.
        let _ =
            self.fwd
                .process_with_scratch(&mut self.fft_in, &mut self.spec, &mut self.scratch_f);
        let norm = 1.0 / (FFT * FFT) as f32 * (2 * HOP) as f32;
        for v in &mut self.spec {
            *v *= norm;
        }
    }

    fn synthesis(&mut self, out: &mut [f32]) {
        self.enh[0].im = 0.0;
        self.enh[NF - 1].im = 0.0;
        let _ =
            self.inv
                .process_with_scratch(&mut self.enh, &mut self.fft_out, &mut self.scratch_i);
        for (v, w) in self.fft_out.iter_mut().zip(&self.window) {
            *v *= w;
        }
        for i in 0..HOP {
            out[i] = self.fft_out[i] + self.synthesis_mem[i];
        }
        self.synthesis_mem.copy_from_slice(&self.fft_out[HOP..]);
    }

    fn encode(&mut self) -> f32 {
        let m = self.m.clone();
        let w = &m.w;
        #[cfg(feature = "profile")]
        {
            self.lap = std::time::Instant::now();
        }
        // Fitur ERB: daya pita (dB), normalisasi rata-rata eksponensial, /40.
        let mut k = 0;
        for (b, &n) in self.erb.iter().enumerate() {
            let mut p = 0.0;
            for j in 0..n {
                p += self.spec[k + j].norm_sqr();
            }
            k += n;
            let db = 10.0 * (p / n as f32 + 1e-10).log10();
            let s = &mut self.mean_norm[b];
            *s = db * (1.0 - ALPHA) + *s * ALPHA;
            self.feat_erb[b] = (db - *s) / 40.0;
        }
        // Fitur kompleks: normalisasi satuan eksponensial, kanal re lalu im.
        for f in 0..NB_DF {
            let v = self.spec[f];
            let s = &mut self.unit_norm[f];
            *s = v.norm() * (1.0 - ALPHA) + *s * ALPHA;
            let d = s.sqrt();
            self.feat_spec[f] = v.re / d;
            self.feat_spec[NB_DF + f] = v.im / d;
        }
        #[cfg(feature = "profile")]
        {
            let n = std::time::Instant::now();
            self.detail[0] += (n - self.lap).as_secs_f64();
            self.lap = n;
        }
        self.erb_hist.push(&self.feat_erb);
        self.spec_hist.push(&self.feat_spec);

        // erb_conv0: 1 -> 64, kernel 3x3, bias, ReLU.
        self.k.conv_t3(
            &self.erb_hist,
            3,
            1,
            NB_ERB,
            w.get("enc.erb_conv0.w"),
            1,
            &mut self.e0,
            CH,
        );
        let b0 = w.get("enc.erb_conv0.b");
        for c in 0..CH {
            for f in 0..32 {
                let v = &mut self.e0[c * 32 + f];
                *v = (*v + b0[c]).max(0.0);
            }
        }
        self.e0_hist.push(&self.e0);
        sep(
            &self.k,
            w,
            "enc.erb_conv1",
            &self.e0_hist,
            32,
            2,
            &mut self.tmp,
            &mut self.e1,
        );
        self.e1_hist.push(&self.e1);
        sep(
            &self.k,
            w,
            "enc.erb_conv2",
            &self.e1_hist,
            16,
            2,
            &mut self.tmp,
            &mut self.e2,
        );
        self.e2_hist.push(&self.e2);
        sep(
            &self.k,
            w,
            "enc.erb_conv3",
            &self.e2_hist,
            8,
            1,
            &mut self.tmp,
            &mut self.e3,
        );
        // df_conv0: 2 -> 64 (kelompok 2), kernel 3x3, lalu 1x1.
        let t = &mut self.tmp[..CH * NB_DF];
        self.k.conv_t3(
            &self.spec_hist,
            3,
            2,
            NB_DF,
            w.get("enc.df_conv0.dw"),
            1,
            t,
            CH,
        );
        self.k.pointwise_relu(
            w.get("enc.df_conv0.pw"),
            w.get("enc.df_conv0.pb"),
            t,
            CH,
            &mut self.c0,
            CH,
        );
        self.c0_hist.push(&self.c0);
        sep(
            &self.k,
            w,
            "enc.df_conv1",
            &self.c0_hist,
            NB_DF,
            2,
            &mut self.tmp,
            &mut self.c1,
        );
        #[cfg(feature = "profile")]
        {
            let n = std::time::Instant::now();
            self.detail[1] += (n - self.lap).as_secs_f64();
            self.lap = n;
        }
        // [C][F] -> [F][C] lalu linear berkelompok.
        transpose_cf(&self.c1, CH, 48, &mut self.flat);
        nn::grouped_linear(w.get("enc.df_fc_emb"), 16, &self.flat, &mut self.v512a);
        nn::relu(&mut self.v512a);
        transpose_cf(&self.e3, CH, 8, &mut self.emb);
        for (e, c) in self.emb.iter_mut().zip(&self.v512a) {
            *e += c;
        }
        nn::grouped_linear(w.get("enc.lin_in"), 16, &self.emb, &mut self.v512a);
        nn::relu(&mut self.v512a);
        nn::gru(
            &self.k,
            &m.gru_w[0],
            &m.gru_r[0],
            w.get("enc.gru0.b"),
            &self.v512a,
            &mut self.enc_h,
            &mut self.gx,
            &mut self.gh,
        );
        nn::grouped_linear(w.get("enc.lin_out"), 16, &self.enc_h, &mut self.emb_enc);
        nn::relu(&mut self.emb_enc);
        #[cfg(feature = "profile")]
        {
            let n = std::time::Instant::now();
            self.detail[2] += (n - self.lap).as_secs_f64();
            self.lap = n;
        }
        let z = nn::dot(&self.emb_enc, w.get("enc.lsnr.w")) + w.get("enc.lsnr.b")[0];
        nn::sigmoid(z) * (MAX_DB_ERB - LSNR_MIN) + LSNR_MIN
    }

    fn erb_decode(&mut self) {
        let m = self.m.clone();
        let w = &m.w;
        #[cfg(feature = "profile")]
        {
            self.lap = std::time::Instant::now();
        }
        nn::grouped_linear(w.get("erb.lin_in"), 16, &self.emb_enc, &mut self.v512a);
        nn::relu(&mut self.v512a);
        nn::gru(
            &self.k,
            &m.gru_w[1],
            &m.gru_r[1],
            w.get("erb.gru0.b"),
            &self.v512a,
            &mut self.erb_h0,
            &mut self.gx,
            &mut self.gh,
        );
        nn::gru(
            &self.k,
            &m.gru_w[2],
            &m.gru_r[2],
            w.get("erb.gru1.b"),
            &self.erb_h0,
            &mut self.erb_h1,
            &mut self.gx,
            &mut self.gh,
        );
        nn::grouped_linear(w.get("erb.lin_out"), 16, &self.erb_h1, &mut self.v512b);
        nn::relu(&mut self.v512b);
        #[cfg(feature = "profile")]
        {
            let n = std::time::Instant::now();
            self.detail[3] += (n - self.lap).as_secs_f64();
            self.lap = n;
        }
        // [F8][C] -> [C][F8]
        transpose_fc(&self.v512b, 8, CH, &mut self.d8);
        nn::pathway_add(
            w.get("erb.conv3p.w"),
            w.get("erb.conv3p.b"),
            &self.e3,
            CH,
            &self.d8,
            &mut self.a8,
        );
        self.t3_hist.push(&self.a8);
        sep(
            &self.k,
            w,
            "erb.convt3",
            &self.t3_hist,
            8,
            1,
            &mut self.tmp,
            &mut self.d8,
        );
        nn::pathway_add(
            w.get("erb.conv2p.w"),
            w.get("erb.conv2p.b"),
            &self.e2,
            CH,
            &self.d8,
            &mut self.a8,
        );
        let t = &mut self.tmp[..CH * 16];
        nn::convtranspose_s2(&self.a8, CH, w.get("erb.convt2.dw"), t);
        self.k.pointwise_relu(
            w.get("erb.convt2.pw"),
            w.get("erb.convt2.pb"),
            t,
            CH,
            &mut self.d16,
            CH,
        );
        nn::pathway_add(
            w.get("erb.conv1p.w"),
            w.get("erb.conv1p.b"),
            &self.e1,
            CH,
            &self.d16,
            &mut self.a16,
        );
        let t = &mut self.tmp[..CH * 32];
        nn::convtranspose_s2(&self.a16, CH, w.get("erb.convt1.dw"), t);
        self.k.pointwise_relu(
            w.get("erb.convt1.pw"),
            w.get("erb.convt1.pb"),
            t,
            CH,
            &mut self.d32,
            CH,
        );
        nn::pathway_add(
            w.get("erb.conv0p.w"),
            w.get("erb.conv0p.b"),
            &self.e0,
            CH,
            &self.d32,
            &mut self.a32,
        );
        self.m_hist.push(&self.a32);
        // conv0_out: 64 -> 1, kernel 2x3, bias, sigmoid.
        let wo = w.get("erb.conv0_out.w");
        let bo = w.get("erb.conv0_out.b")[0];
        for f in 0..NB_ERB {
            let mut s = bo;
            for t in 0..2 {
                let x = self.m_hist.frame(t);
                for c in 0..CH {
                    let xc = &x[c * 32..(c + 1) * 32];
                    let wk = &wo[(c * 2 + t) * 3..(c * 2 + t) * 3 + 3];
                    if f >= 1 {
                        s += wk[0] * xc[f - 1];
                    }
                    s += wk[1] * xc[f];
                    if f + 1 < 32 {
                        s += wk[2] * xc[f + 1];
                    }
                }
            }
            self.mask[f] = nn::sigmoid(s);
        }
        #[cfg(feature = "profile")]
        {
            self.detail[4] += self.lap.elapsed().as_secs_f64();
        }
    }

    fn df_decode(&mut self) {
        let m = self.m.clone();
        let w = &m.w;
        #[cfg(feature = "profile")]
        {
            self.lap = std::time::Instant::now();
        }
        nn::grouped_linear(w.get("df.lin_in"), 8, &self.emb_enc, &mut self.v512a);
        nn::relu(&mut self.v512a);
        let [h0, h1, h2] = &mut self.df_h;
        let (k, gw, gr) = (&self.k, &m.gru_w, &m.gru_r);
        nn::gru(
            k,
            &gw[3],
            &gr[3],
            w.get("df.gru0.b"),
            &self.v512a,
            h0,
            &mut self.gx,
            &mut self.gh,
        );
        nn::gru(
            k,
            &gw[4],
            &gr[4],
            w.get("df.gru1.b"),
            h0,
            h1,
            &mut self.gx,
            &mut self.gh,
        );
        nn::gru(
            k,
            &gw[5],
            &gr[5],
            w.get("df.gru2.b"),
            h1,
            h2,
            &mut self.gx,
            &mut self.gh,
        );
        nn::grouped_linear(w.get("df.skip"), 16, &self.emb_enc, &mut self.v512b);
        for (s, h) in self.v512b.iter_mut().zip(h2.iter()) {
            *s += h;
        }
        nn::grouped_linear(w.get("df.out"), 16, &self.v512b, &mut self.df_o);
        for v in &mut self.df_o {
            *v = v.tanh();
        }
        #[cfg(feature = "profile")]
        {
            let n = std::time::Instant::now();
            self.detail[5] += (n - self.lap).as_secs_f64();
            self.lap = n;
        }
        // df_convp: 64 -> 10 (kelompok 2), kernel waktu 5, lalu 1x1, ReLU.
        self.convp_hist.push(&self.c0);
        self.k.convp_dw(
            &self.convp_hist,
            w.get("df.convp.dw"),
            NB_DF,
            &mut self.convp,
        );
        self.k.pointwise_relu(
            w.get("df.convp.pw"),
            w.get("df.convp.pb"),
            &self.convp,
            10,
            &mut self.convp2,
            10,
        );
        for f in 0..NB_DF {
            for k in 0..10 {
                self.coefs[f * 10 + k] = self.df_o[f * 10 + k] + self.convp2[k * NB_DF + f];
            }
        }
        #[cfg(feature = "profile")]
        {
            self.detail[6] += self.lap.elapsed().as_secs_f64();
        }
    }
}

/// Post-filter DeepFilterNet (libDF `post_filter`): redam tambahan per bin
/// berdasarkan gain efektif `g = |enh| / |noisy|`. Sama dengan libDF, hanya
/// kelipatan 4 bin pertama yang diproses (bin Nyquist terakhir tidak).
fn post_filter(noisy: &[Complex32], enh: &mut [Complex32], beta: f32) {
    let beta_p1 = beta + 1.0;
    let eps = 1e-12f32;
    let n4 = noisy.len().min(enh.len()) / 4 * 4;
    for (n, e) in noisy[..n4].iter().zip(&mut enh[..n4]) {
        let g = (e.norm() / (n.norm() + eps)).min(1.0).max(eps);
        let g_sin = g * (g * std::f32::consts::FRAC_PI_2).sin();
        let r = g / g_sin;
        let pf = (beta_p1 * g / (1.0 + beta * r * r)) / g;
        *e *= pf;
    }
}

/// Konvolusi terpisah: depthwise `kt x 3` lalu 1x1 + bias + ReLU.
#[allow(clippy::too_many_arguments)]
fn sep(
    k: &Kernels,
    w: &Weights,
    name: &str,
    hist: &History,
    f_in: usize,
    stride: usize,
    tmp: &mut [f32],
    out: &mut [f32],
) {
    let (dwn, pwn, pbn) = names(name);
    let kt = w.get(dwn).len() / (CH * 3);
    let f_out = out.len() / CH;
    let t = &mut tmp[..CH * f_out];
    k.conv_t3(hist, kt, CH, f_in, w.get(dwn), stride, t, CH);
    k.pointwise_relu(w.get(pwn), w.get(pbn), t, CH, out, CH);
}

/// Nama tensor depthwise, pointwise, dan bias untuk lapisan terpisah.
fn names(layer: &str) -> (&'static str, &'static str, &'static str) {
    match layer {
        "enc.erb_conv1" => ("enc.erb_conv1.dw", "enc.erb_conv1.pw", "enc.erb_conv1.pb"),
        "enc.erb_conv2" => ("enc.erb_conv2.dw", "enc.erb_conv2.pw", "enc.erb_conv2.pb"),
        "enc.erb_conv3" => ("enc.erb_conv3.dw", "enc.erb_conv3.pw", "enc.erb_conv3.pb"),
        "enc.df_conv1" => ("enc.df_conv1.dw", "enc.df_conv1.pw", "enc.df_conv1.pb"),
        _ => ("erb.convt3.dw", "erb.convt3.pw", "erb.convt3.pb"),
    }
}

fn transpose_cf(x: &[f32], c: usize, f: usize, out: &mut [f32]) {
    for ci in 0..c {
        for fi in 0..f {
            out[fi * c + ci] = x[ci * f + fi];
        }
    }
}

fn transpose_fc(x: &[f32], f: usize, c: usize, out: &mut [f32]) {
    for fi in 0..f {
        for ci in 0..c {
            out[ci * f + fi] = x[fi * c + ci];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erb_widths_cover_all_bins() {
        let e = erb_widths();
        assert_eq!(e.iter().sum::<usize>(), NF);
        assert!(e.iter().all(|&n| n >= MIN_ERB_FREQS));
    }

    #[test]
    fn processes_noise_with_synthetic_weights_and_stays_finite() {
        let w = Weights::parse(&weights::synthetic(7)).unwrap();
        let mut d = Dfn::new(Arc::new(Model::new(w)));
        let mut s = 1u32;
        let mut out = [0.0f32; HOP];
        for frame in 0..50 {
            let mut x = [0.0f32; HOP];
            for v in &mut x {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                *v = (s as f32 / u32::MAX as f32 - 0.5) * 0.2;
            }
            if frame == 10 {
                x[3] = f32::NAN;
                x[4] = f32::INFINITY;
            }
            let l = d.process(&x, &mut out);
            assert!(l.is_finite());
            assert!(out.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn silent_frame_clears_stft_memory() {
        let w = Weights::parse(&weights::synthetic(5)).unwrap();
        let mut d = Dfn::new(Arc::new(Model::new(w)));
        let mut out = [0.0f32; HOP];
        let x: Vec<f32> = (0..HOP).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
        for _ in 0..5 {
            d.process(&x, &mut out);
        }
        assert!(d.synthesis_mem.iter().any(|&v| v != 0.0));
        d.process(&[0.0; HOP], &mut out);
        assert!(d.analysis_mem.iter().all(|&v| v == 0.0));
        assert!(d.synthesis_mem.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn silent_input_gives_silence() {
        let w = Weights::parse(&weights::synthetic(3)).unwrap();
        let mut d = Dfn::new(Arc::new(Model::new(w)));
        let mut out = [1.0f32; HOP];
        d.process(&[0.0; HOP], &mut out);
        assert!(out.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn post_filter_keeps_unity_gain_and_deepens_attenuation() {
        let noisy = [Complex32::new(1.0, 0.0); 8];
        // g = 1 tidak berubah; g = 0,5 diredam lebih; g = 0 tetap 0.
        let mut enh = [Complex32::new(1.0, 0.0); 8];
        enh[4] = Complex32::new(0.0, 0.5);
        enh[5] = Complex32::new(0.0, 0.0);
        post_filter(&noisy, &mut enh, POST_FILTER_BETA);
        assert!((enh[0].re - 1.0).abs() < 1e-6);
        assert!(
            enh[4].norm() < 0.5 && enh[4].norm() > 0.4,
            "{}",
            enh[4].norm()
        );
        assert_eq!(enh[5], Complex32::new(0.0, 0.0));
        assert!(enh.iter().all(|v| v.re.is_finite() && v.im.is_finite()));
    }

    #[test]
    fn post_filter_beta_is_clamped() {
        let w = Weights::parse(&weights::synthetic(4)).unwrap();
        let mut d = Dfn::new(Arc::new(Model::with_precision(w, Precision::F32)));
        assert_eq!(d.post_filter_beta(), POST_FILTER_BETA);
        d.set_post_filter_beta(f32::NAN);
        assert_eq!(d.post_filter_beta(), 0.0);
        d.set_post_filter_beta(5.0);
        assert_eq!(d.post_filter_beta(), 1.0);
        d.set_post_filter_beta(-1.0);
        assert_eq!(d.post_filter_beta(), 0.0);
    }
}
