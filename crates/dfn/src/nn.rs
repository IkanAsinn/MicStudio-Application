//! Operasi jaringan untuk satu bingkai (streaming). Tata letak tensor sama
//! dengan ONNX DFN3: kanal lalu frekuensi (`x[c * f_len + f]`). Semua fungsi
//! menulis ke buffer yang sudah ada; tidak ada alokasi.

/// Riwayat `k` bingkai terakhir (terlama di depan), awalnya nol: setara pad
/// kausal nol di awal sumbu waktu.
pub struct History {
    len: usize,
    buf: Vec<f32>,
}

impl History {
    pub fn new(k: usize, len: usize) -> Self {
        History {
            len,
            buf: vec![0.0; k * len],
        }
    }
    pub fn push(&mut self, x: &[f32]) {
        let n = self.buf.len();
        self.buf.copy_within(self.len.., 0);
        self.buf[n - self.len..].copy_from_slice(&x[..self.len]);
    }
    pub fn frame(&self, kt: usize) -> &[f32] {
        &self.buf[kt * self.len..(kt + 1) * self.len]
    }
    pub fn reset(&mut self) {
        self.buf.fill(0.0);
    }
}

#[inline]
pub fn relu(x: &mut [f32]) {
    for v in x {
        *v = v.max(0.0);
    }
}

#[inline]
pub fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Hasil kali titik dengan 8 akumulator (divektorkan kompiler).
#[inline]
pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len());
    let (a, b) = (&a[..n], &b[..n]);
    let mut acc = [0.0f32; 8];
    let mut ca = a.chunks_exact(8);
    let mut cb = b.chunks_exact(8);
    for (x, y) in (&mut ca).zip(&mut cb) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    let mut s = 0.0;
    for (x, y) in ca.remainder().iter().zip(cb.remainder()) {
        s += x * y;
    }
    s + acc.iter().sum::<f32>()
}

/// Matriks bobot besar (GRU): f32 atau f16 (separuh lalu lintas memori).
pub enum Mat {
    F32(Vec<f32>),
    F16(Vec<u16>),
    /// int8 simetris dengan skala per baris: `w[i][j] = q[i][j] * scale[i]`.
    I8 {
        q: Vec<i8>,
        scale: Vec<f32>,
    },
}

impl Mat {
    /// Kuantisasi int8 per baris (`cols` kolom).
    pub fn quantize_i8(w: &[f32], cols: usize) -> Mat {
        let rows = w.len() / cols;
        let mut q = Vec::with_capacity(w.len());
        let mut scale = Vec::with_capacity(rows);
        for row in w.chunks_exact(cols) {
            let m = row.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            let s = if m > 0.0 { m / 127.0 } else { 1.0 };
            scale.push(s);
            q.extend(
                row.iter()
                    .map(|v| (v / s).round().clamp(-127.0, 127.0) as i8),
            );
        }
        Mat::I8 { q, scale }
    }
}

/// Kernel yang tersedia di CPU ini (dideteksi sekali di `Dfn::new`).
#[derive(Clone, Copy)]
pub struct Kernels {
    avx2: bool,
}

impl Kernels {
    pub fn detect() -> Self {
        #[cfg(target_arch = "x86_64")]
        let avx2 = std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c");
        #[cfg(not(target_arch = "x86_64"))]
        let avx2 = false;
        Kernels { avx2 }
    }

    /// Tanpa SIMD (untuk tes pembanding).
    #[cfg(test)]
    pub fn scalar() -> Self {
        Kernels { avx2: false }
    }

    pub fn simd(&self) -> bool {
        self.avx2
    }

    /// [`pointwise_relu`] dengan AVX2/FMA bila tersedia.
    pub fn pointwise_relu(
        &self,
        pw: &[f32],
        b: &[f32],
        x: &[f32],
        cin: usize,
        out: &mut [f32],
        cout: usize,
    ) {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            let f = x.len() / cin;
            if f % 8 == 0
                && x.len() == cin * f
                && out.len() == cout * f
                && pw.len() == cout * cin
                && b.len() == cout
            {
                // SAFETY: fitur avx2/fma sudah dideteksi; ukuran dicek di atas.
                unsafe { x86::pointwise_relu(pw, b, x, cin, out, cout) };
                return;
            }
        }
        pointwise_relu(pw, b, x, cin, out, cout);
    }

    /// [`convp_dw`], dikompilasi ulang dengan AVX2 bila tersedia.
    pub fn convp_dw(&self, hist: &History, dw: &[f32], f: usize, out: &mut [f32]) {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: fitur avx2/fma sudah dideteksi; badan fungsi aman.
            unsafe { x86::convp_dw(hist, dw, f, out) };
            return;
        }
        convp_dw(hist, dw, f, out);
    }

    /// [`conv_t3`], dikompilasi ulang dengan AVX2 bila tersedia.
    #[allow(clippy::too_many_arguments)]
    pub fn conv_t3(
        &self,
        hist: &History,
        kt: usize,
        cin: usize,
        f_in: usize,
        w: &[f32],
        stride: usize,
        out: &mut [f32],
        cout: usize,
    ) {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: fitur avx2/fma sudah dideteksi; badan fungsi aman.
            unsafe { x86::conv_t3(hist, kt, cin, f_in, w, stride, out, cout) };
            return;
        }
        conv_t3(hist, kt, cin, f_in, w, stride, out, cout);
    }

    /// `out[i] = w[i, :] . x` (`out.len()` baris, `x.len()` kolom).
    pub fn matvec(&self, w: &Mat, x: &[f32], out: &mut [f32]) {
        let cols = x.len();
        #[cfg(target_arch = "x86_64")]
        if self.avx2 && cols % 16 == 0 && cols <= x86_i8::MAX_COLS && out.len() % 4 == 0 {
            // SAFETY: fitur avx2/fma/f16c sudah dideteksi; ukuran dicek di
            // dalam fungsi sebelum akses.
            unsafe {
                match w {
                    Mat::F32(w) => x86::matvec_f32(w, x, out),
                    Mat::F16(w) => x86::matvec_f16(w, x, out),
                    Mat::I8 { q, scale } => x86::matvec_i8(q, scale, x, out),
                }
            }
            return;
        }
        match w {
            Mat::F32(w) => {
                for (o, row) in out.iter_mut().zip(w.chunks_exact(cols)) {
                    *o = dot(row, x);
                }
            }
            Mat::F16(w) => {
                for (o, row) in out.iter_mut().zip(w.chunks_exact(cols)) {
                    *o = row.iter().zip(x).map(|(&h, &v)| f16_to_f32(h) * v).sum();
                }
            }
            Mat::I8 { q, scale } => {
                for ((o, row), s) in out.iter_mut().zip(q.chunks_exact(cols)).zip(scale) {
                    *o = row
                        .iter()
                        .zip(x)
                        .map(|(&a, &v)| f32::from(a) * v)
                        .sum::<f32>()
                        * s;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn hsum(v: __m256) -> f32 {
        let lo = _mm256_castps256_ps128(v);
        let hi = _mm256_extractf128_ps(v, 1);
        let s = _mm_add_ps(lo, hi);
        let s = _mm_add_ps(s, _mm_movehl_ps(s, s));
        let s = _mm_add_ss(s, _mm_shuffle_ps(s, s, 1));
        _mm_cvtss_f32(s)
    }

    pub use super::x86_i8::matvec_i8;

    /// # Safety
    /// CPU mendukung avx2 dan fma.
    #[allow(clippy::too_many_arguments)]
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn conv_t3(
        hist: &super::History,
        kt: usize,
        cin: usize,
        f_in: usize,
        w: &[f32],
        stride: usize,
        out: &mut [f32],
        cout: usize,
    ) {
        super::conv_t3_body(hist, kt, cin, f_in, w, stride, out, cout);
    }

    /// # Safety
    /// CPU mendukung avx2 dan fma.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn convp_dw(hist: &super::History, dw: &[f32], f: usize, out: &mut [f32]) {
        super::convp_dw_body(hist, dw, f, out);
    }

    /// Titik 1x1 + bias + ReLU: blok 4 kanal keluaran x 16 (atau 8) frekuensi
    /// di register.
    ///
    /// # Safety
    /// CPU mendukung avx2 dan fma; `x.len() == cin * f`, `f % 8 == 0`,
    /// `out.len() == cout * f`, `pw.len() == cout * cin`, `b.len() == cout`.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn pointwise_relu(
        pw: &[f32],
        b: &[f32],
        x: &[f32],
        cin: usize,
        out: &mut [f32],
        cout: usize,
    ) {
        let f = x.len() / cin;
        assert!(f % 8 == 0 && x.len() == cin * f && out.len() == cout * f);
        assert!(pw.len() == cout * cin && b.len() == cout);
        let xp = x.as_ptr();
        let wp = pw.as_ptr();
        let op = out.as_mut_ptr();
        let zero = _mm256_setzero_ps();
        let mut o = 0;
        // SAFETY: semua indeks < batas yang dicek assert di atas.
        unsafe {
            while o + 4 <= cout {
                let mut j = 0;
                while j + 16 <= f {
                    let mut a = [_mm256_setzero_ps(); 8];
                    for r in 0..4 {
                        a[2 * r] = _mm256_set1_ps(b[o + r]);
                        a[2 * r + 1] = a[2 * r];
                    }
                    for c in 0..cin {
                        let x0 = _mm256_loadu_ps(xp.add(c * f + j));
                        let x1 = _mm256_loadu_ps(xp.add(c * f + j + 8));
                        for r in 0..4 {
                            let wv = _mm256_set1_ps(*wp.add((o + r) * cin + c));
                            a[2 * r] = _mm256_fmadd_ps(wv, x0, a[2 * r]);
                            a[2 * r + 1] = _mm256_fmadd_ps(wv, x1, a[2 * r + 1]);
                        }
                    }
                    for r in 0..4 {
                        _mm256_storeu_ps(op.add((o + r) * f + j), _mm256_max_ps(a[2 * r], zero));
                        _mm256_storeu_ps(
                            op.add((o + r) * f + j + 8),
                            _mm256_max_ps(a[2 * r + 1], zero),
                        );
                    }
                    j += 16;
                }
                if j < f {
                    let mut a = [_mm256_setzero_ps(); 4];
                    for r in 0..4 {
                        a[r] = _mm256_set1_ps(b[o + r]);
                    }
                    for c in 0..cin {
                        let x0 = _mm256_loadu_ps(xp.add(c * f + j));
                        for r in 0..4 {
                            let wv = _mm256_set1_ps(*wp.add((o + r) * cin + c));
                            a[r] = _mm256_fmadd_ps(wv, x0, a[r]);
                        }
                    }
                    for r in 0..4 {
                        _mm256_storeu_ps(op.add((o + r) * f + j), _mm256_max_ps(a[r], zero));
                    }
                }
                o += 4;
            }
        }
        if o < cout {
            super::pointwise_relu(&pw[o * cin..], &b[o..], x, cin, &mut out[o * f..], cout - o);
        }
    }

    /// # Safety
    /// CPU mendukung avx2 dan fma.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn hsum_pub(v: __m256) -> f32 {
        // SAFETY: fitur sama dengan pemanggil.
        unsafe { hsum(v) }
    }

    /// # Safety
    /// CPU mendukung avx2 dan fma.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn matvec_f32(w: &[f32], x: &[f32], out: &mut [f32]) {
        let cols = x.len();
        let rows = out.len();
        assert!(w.len() >= rows * cols && cols % 8 == 0 && rows % 4 == 0);
        let wp = w.as_ptr();
        let xp = x.as_ptr();
        for r in (0..rows).step_by(4) {
            // SAFETY: r + 3 < rows dan c + 8 <= cols, jadi semua pemuatan di
            // dalam `w` dan `x` (dicek oleh assert di atas).
            unsafe {
                let (mut a0, mut a1, mut a2, mut a3) = (
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                );
                let base = wp.add(r * cols);
                for c in (0..cols).step_by(8) {
                    let xv = _mm256_loadu_ps(xp.add(c));
                    a0 = _mm256_fmadd_ps(_mm256_loadu_ps(base.add(c)), xv, a0);
                    a1 = _mm256_fmadd_ps(_mm256_loadu_ps(base.add(cols + c)), xv, a1);
                    a2 = _mm256_fmadd_ps(_mm256_loadu_ps(base.add(2 * cols + c)), xv, a2);
                    a3 = _mm256_fmadd_ps(_mm256_loadu_ps(base.add(3 * cols + c)), xv, a3);
                }
                out[r] = hsum(a0);
                out[r + 1] = hsum(a1);
                out[r + 2] = hsum(a2);
                out[r + 3] = hsum(a3);
            }
        }
    }

    /// # Safety
    /// CPU mendukung avx2, fma, dan f16c.
    #[target_feature(enable = "avx2,fma,f16c")]
    pub unsafe fn matvec_f16(w: &[u16], x: &[f32], out: &mut [f32]) {
        let cols = x.len();
        let rows = out.len();
        assert!(w.len() >= rows * cols && cols % 8 == 0 && rows % 4 == 0);
        let wp = w.as_ptr();
        let xp = x.as_ptr();
        for r in (0..rows).step_by(4) {
            // SAFETY: sama dengan matvec_f32; 8 u16 = 16 byte per pemuatan.
            unsafe {
                let (mut a0, mut a1, mut a2, mut a3) = (
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                    _mm256_setzero_ps(),
                );
                let base = wp.add(r * cols);
                let ld = |p: *const u16| _mm256_cvtph_ps(_mm_loadu_si128(p.cast()));
                for c in (0..cols).step_by(8) {
                    let xv = _mm256_loadu_ps(xp.add(c));
                    a0 = _mm256_fmadd_ps(ld(base.add(c)), xv, a0);
                    a1 = _mm256_fmadd_ps(ld(base.add(cols + c)), xv, a1);
                    a2 = _mm256_fmadd_ps(ld(base.add(2 * cols + c)), xv, a2);
                    a3 = _mm256_fmadd_ps(ld(base.add(3 * cols + c)), xv, a3);
                }
                out[r] = hsum(a0);
                out[r + 1] = hsum(a1);
                out[r + 2] = hsum(a2);
                out[r + 3] = hsum(a3);
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
mod x86_i8 {
    use std::arch::x86_64::*;

    /// Kolom maksimum untuk kuantisasi masukan di stack.
    pub const MAX_COLS: usize = 1024;

    /// Bobot int8 x masukan int16 (`vpmaddwd`, 16 MAC per instruksi). Masukan
    /// dikuantisasi dinamis: skala `max|x| / 32767` (galat relatif <= 1.5e-5).
    /// Akumulator per lajur paling banyak `cols/16 * 2 * 127 * 32767` (266 juta
    /// untuk 512 kolom), jauh di bawah batas i32; penjumlahan antar-lajur
    /// dilakukan dalam f32.
    ///
    /// # Safety
    /// CPU mendukung avx2 dan fma.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn matvec_i8(q: &[i8], scale: &[f32], x: &[f32], out: &mut [f32]) {
        let cols = x.len();
        let rows = out.len();
        assert!(
            q.len() >= rows * cols
                && scale.len() >= rows
                && cols % 16 == 0
                && cols <= MAX_COLS
                && rows % 4 == 0
        );
        let m = x.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        if m <= 0.0 || !m.is_finite() {
            out.fill(0.0);
            return;
        }
        let sx = m / 32767.0;
        let inv = 1.0 / sx;
        let mut xq = [0i16; MAX_COLS];
        for (d, v) in xq.iter_mut().zip(x) {
            *d = (v * inv).round().clamp(-32767.0, 32767.0) as i16;
        }
        let qp = q.as_ptr();
        let xp = xq.as_ptr();
        for r in (0..rows).step_by(4) {
            // SAFETY: indeks dalam batas yang dicek assert; 16 i8 dan 16 i16
            // per pemuatan.
            unsafe {
                let (mut a0, mut a1, mut a2, mut a3) = (
                    _mm256_setzero_si256(),
                    _mm256_setzero_si256(),
                    _mm256_setzero_si256(),
                    _mm256_setzero_si256(),
                );
                let base = qp.add(r * cols);
                let ld = |p: *const i8| _mm256_cvtepi8_epi16(_mm_loadu_si128(p.cast()));
                // Ambil lebih dulu baris 16 di depan (8 KB)
                // agar pembacaan RAM tumpang-tindih dengan hitungan.
                let next = qp.add(((r + 16) % rows) * cols);
                for c in (0..cols).step_by(16) {
                    if c % 64 == 0 {
                        _mm_prefetch::<_MM_HINT_T0>(next.add(c));
                        _mm_prefetch::<_MM_HINT_T0>(next.add(cols + c));
                        _mm_prefetch::<_MM_HINT_T0>(next.add(2 * cols + c));
                        _mm_prefetch::<_MM_HINT_T0>(next.add(3 * cols + c));
                    }
                    let xv = _mm256_loadu_si256(xp.add(c).cast());
                    a0 = _mm256_add_epi32(a0, _mm256_madd_epi16(ld(base.add(c)), xv));
                    a1 = _mm256_add_epi32(a1, _mm256_madd_epi16(ld(base.add(cols + c)), xv));
                    a2 = _mm256_add_epi32(a2, _mm256_madd_epi16(ld(base.add(2 * cols + c)), xv));
                    a3 = _mm256_add_epi32(a3, _mm256_madd_epi16(ld(base.add(3 * cols + c)), xv));
                }
                let h = |a: __m256i| super::x86::hsum_pub(_mm256_cvtepi32_ps(a)) * sx;
                out[r] = h(a0) * scale[r];
                out[r + 1] = h(a1) * scale[r + 1];
                out[r + 2] = h(a2) * scale[r + 2];
                out[r + 3] = h(a3) * scale[r + 3];
            }
        }
    }
}

/// f32 ke f16 (IEEE 754 binary16), pembulatan ke genap terdekat.
pub fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let exp = ((x >> 23) & 0xff) as i32;
    let mant = x & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if mant != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = mant | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = 1u32 << (shift - 1);
        let rounded = (m + half - 1 + ((m >> shift) & 1)) >> shift;
        return sign | rounded as u16;
    }
    let rounded = mant + 0xfff + ((mant >> 13) & 1);
    let (mut e, mut m) = (e as u32, rounded);
    if m & 0x80_0000 != 0 {
        m = 0;
        e += 1;
    }
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    sign | ((e << 10) as u16) | ((m >> 13) as u16)
}

/// f16 ke f32 (eksak).
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = u32::from((h >> 10) & 0x1f);
    let mant = u32::from(h & 0x3ff);
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            // subnormal: normalisasi
            let mut e = 113u32;
            let mut m = mant;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3ff) << 13)
        }
    } else if exp == 0x1f {
        sign | 0x7f80_0000 | (mant << 13)
    } else {
        sign | ((exp + 112) << 23) | (mant << 13)
    };
    f32::from_bits(bits)
}

#[inline]
fn axpy(y: &mut [f32], a: f32, x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y += a * x;
    }
}

/// Linear berkelompok (`GroupedLinearEinsum`, `btgi,gih->btgh`): bobot
/// `[g][i][h]`, masukan `g*i`, keluaran `g*h`.
pub fn grouped_linear(w: &[f32], groups: usize, x: &[f32], out: &mut [f32]) {
    let i_len = x.len() / groups;
    let h_len = out.len() / groups;
    out.fill(0.0);
    for g in 0..groups {
        let o = &mut out[g * h_len..(g + 1) * h_len];
        for i in 0..i_len {
            let wi = &w[(g * i_len + i) * h_len..(g * i_len + i + 1) * h_len];
            axpy(o, x[g * i_len + i], wi);
        }
    }
}

/// GRU ONNX satu langkah, `linear_before_reset = 1`, urutan gerbang z, r, h.
/// `w`, `r`: `[3H][in]`, `[3H][H]`; `b`: `[Wb(3H), Rb(3H)]`.
#[allow(clippy::too_many_arguments)]
pub fn gru(
    k: &Kernels,
    w: &Mat,
    r: &Mat,
    b: &[f32],
    x: &[f32],
    h: &mut [f32],
    gx: &mut [f32],
    gh: &mut [f32],
) {
    let hn = h.len();
    k.matvec(w, x, gx);
    k.matvec(r, h, gh);
    let (wb, rb) = b.split_at(3 * hn);
    for j in 0..hn {
        let z = sigmoid(gx[j] + wb[j] + gh[j] + rb[j]);
        let rr = sigmoid(gx[hn + j] + wb[hn + j] + gh[hn + j] + rb[hn + j]);
        let n = (gx[2 * hn + j] + wb[2 * hn + j] + rr * (gh[2 * hn + j] + rb[2 * hn + j])).tanh();
        h[j] = (1.0 - z) * n + z * h[j];
    }
}

/// Konvolusi berkelompok kernel `kt x 3` (waktu kausal dari `hist`, frekuensi
/// pad 1 kiri-kanan, langkah frekuensi `stride`). Bobot `[cout][1][kt][3]`:
/// satu kanal masukan per kanal keluaran, kanal masukan `o / (cout / cin)`.
#[allow(clippy::too_many_arguments)]
pub fn conv_t3(
    hist: &History,
    kt: usize,
    cin: usize,
    f_in: usize,
    w: &[f32],
    stride: usize,
    out: &mut [f32],
    cout: usize,
) {
    conv_t3_body(hist, kt, cin, f_in, w, stride, out, cout);
}

/// Badan [`conv_t3`]; `inline(always)` agar versi AVX2 ikut divektorkan.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn conv_t3_body(
    hist: &History,
    kt: usize,
    cin: usize,
    f_in: usize,
    w: &[f32],
    stride: usize,
    out: &mut [f32],
    cout: usize,
) {
    let f_out = out.len() / cout;
    let per = cout / cin;
    out.fill(0.0);
    for o in 0..cout {
        let ci = o / per;
        let y = &mut out[o * f_out..(o + 1) * f_out];
        for t in 0..kt {
            let x = &hist.frame(t)[ci * f_in..(ci + 1) * f_in];
            let wk = &w[(o * kt + t) * 3..(o * kt + t) * 3 + 3];
            let (w0, w1, w2) = (wk[0], wk[1], wk[2]);
            if stride == 1 && f_out == f_in && f_in >= 2 {
                // Tepi dulu, lalu bagian tengah tanpa cabang (divektorkan).
                y[0] += w1 * x[0] + w2 * x[1];
                y[f_in - 1] += w0 * x[f_in - 2] + w1 * x[f_in - 1];
                let n = f_in - 2;
                let (xl, xm, xr) = (&x[..n], &x[1..n + 1], &x[2..n + 2]);
                for (((yv, &a), &b), &c) in y[1..n + 1].iter_mut().zip(xl).zip(xm).zip(xr) {
                    *yv += w0 * a + w1 * b + w2 * c;
                }
                continue;
            }
            for (fo, yv) in y.iter_mut().enumerate() {
                let base = fo * stride;
                // indeks masukan base - 1 + kf
                let mut s = 0.0;
                if base >= 1 {
                    s += w0 * x[base - 1];
                }
                s += w1 * x[base];
                if base + 1 < f_in {
                    s += w2 * x[base + 1];
                }
                *yv += s;
            }
        }
    }
}

/// Depthwise waktu `df_convp`: 64 -> 10 kanal (2 kelompok @ 32 masukan),
/// kernel waktu 5 dari `hist`. Bobot `[10][32][5]`.
pub fn convp_dw(hist: &History, dw: &[f32], f: usize, out: &mut [f32]) {
    convp_dw_body(hist, dw, f, out);
}

#[inline(always)]
fn convp_dw_body(hist: &History, dw: &[f32], f: usize, out: &mut [f32]) {
    out.fill(0.0);
    for k in 0..10 {
        let g = k / 5;
        let y = &mut out[k * f..(k + 1) * f];
        for i in 0..32 {
            for t in 0..5 {
                let wv = dw[k * 160 + i * 5 + t];
                let x = &hist.frame(t)[(g * 32 + i) * f..(g * 32 + i + 1) * f];
                for (yv, xv) in y.iter_mut().zip(x) {
                    *yv += wv * xv;
                }
            }
        }
    }
}

/// Konvolusi titik (1x1) penuh: `pw` `[cout][cin]`, `b` `[cout]`, lalu ReLU.
pub fn pointwise_relu(pw: &[f32], b: &[f32], x: &[f32], cin: usize, out: &mut [f32], cout: usize) {
    let f = x.len() / cin;
    for o in 0..cout {
        let y = &mut out[o * f..(o + 1) * f];
        y.fill(b[o]);
        for c in 0..cin {
            axpy(y, pw[o * cin + c], &x[c * f..(c + 1) * f]);
        }
        relu(y);
    }
}

/// Konvolusi transposisi per kanal kernel 1x3, langkah 2, pad 1, padding
/// keluaran 1: `f_out = 2 * f_in`.
pub fn convtranspose_s2(x: &[f32], ch: usize, w: &[f32], out: &mut [f32]) {
    let f_in = x.len() / ch;
    let f_out = out.len() / ch;
    out.fill(0.0);
    for c in 0..ch {
        let xi = &x[c * f_in..(c + 1) * f_in];
        let y = &mut out[c * f_out..(c + 1) * f_out];
        let wk = &w[c * 3..c * 3 + 3];
        for (i, &v) in xi.iter().enumerate() {
            for (k, &wv) in wk.iter().enumerate() {
                let o = 2 * i + k;
                if o >= 1 && o - 1 < f_out {
                    y[o - 1] += v * wv;
                }
            }
        }
    }
}

/// Jalur encoder ke decoder (`convXp`): 1x1 per kanal dengan bias, ReLU,
/// lalu ditambah `add`.
pub fn pathway_add(w: &[f32], b: &[f32], x: &[f32], ch: usize, add: &[f32], out: &mut [f32]) {
    let f = x.len() / ch;
    for c in 0..ch {
        for i in 0..f {
            let k = c * f + i;
            out[k] = (w[c] * x[k] + b[c]).max(0.0) + add[k];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convtranspose_matches_definition() {
        // f_in 4 -> f_out 8; o = 2i + k - 1.
        let x = [1.0, 2.0, 3.0, 4.0];
        let w = [0.5, 1.0, -1.0];
        let mut y = [0.0; 8];
        convtranspose_s2(&x, 1, &w, &mut y);
        let mut want = [0.0f32; 8];
        for i in 0..4 {
            for k in 0..3 {
                let o = 2 * i + k;
                if (1..=8).contains(&o) {
                    want[o - 1] += x[i] * w[k];
                }
            }
        }
        assert_eq!(y, want);
    }

    #[test]
    fn grouped_linear_matches_einsum() {
        let groups = 2;
        let (i_len, h_len) = (3, 2);
        let x: Vec<f32> = (0..6).map(|v| v as f32).collect();
        let w: Vec<f32> = (0..12).map(|v| v as f32 * 0.1).collect();
        let mut out = [0.0; 4];
        grouped_linear(&w, groups, &x, &mut out);
        for g in 0..groups {
            for h in 0..h_len {
                let want: f32 = (0..i_len)
                    .map(|i| x[g * i_len + i] * w[(g * i_len + i) * h_len + h])
                    .sum();
                assert!((out[g * h_len + h] - want).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn f16_conversion_rounds_to_nearest_and_roundtrips() {
        for (v, h) in [
            (0.0f32, 0x0000u16),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (65504.0, 0x7bff),
            (1e6, 0x7c00),
            (5.960_464_5e-8, 0x0001),
            (0.333_333_34, 0x3555),
        ] {
            assert_eq!(f32_to_f16(v), h, "{v}");
        }
        for h in 0u16..0x7c00 {
            assert_eq!(f32_to_f16(f16_to_f32(h)), h);
        }
        // Galat relatif <= 2^-11 untuk nilai normal.
        for i in 1..10_000 {
            let v = (i as f32 * 0.000_37).sin() * 3.0;
            let back = f16_to_f32(f32_to_f16(v));
            assert!((back - v).abs() <= v.abs() * 4.9e-4 + 6e-8, "{v} {back}");
        }
    }

    #[test]
    fn simd_matvec_matches_scalar() {
        let k = Kernels::detect();
        let (rows, cols) = (12, 64);
        let w: Vec<f32> = (0..rows * cols)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) * 0.01)
            .collect();
        let x: Vec<f32> = (0..cols).map(|i| (i as f32 * 0.3).cos()).collect();
        let wh = Mat::F16(w.iter().map(|&v| f32_to_f16(v)).collect());
        let wq = Mat::quantize_i8(&w, cols);
        let wf = Mat::F32(w);
        for m in [&wf, &wh, &wq] {
            let (mut a, mut b) = (vec![0.0; rows], vec![0.0; rows]);
            k.matvec(m, &x, &mut a);
            Kernels::scalar().matvec(m, &x, &mut b);
            for (p, q) in a.iter().zip(&b) {
                assert!((p - q).abs() < 1e-4, "{p} {q}");
            }
        }
    }

    #[test]
    fn simd_convs_match_scalar() {
        let k = Kernels::detect();
        let val = |i: usize| ((i * 53 % 97) as f32 - 48.0) * 0.02;
        // Titik: cout 64 dan 10 (sisa baris), F 96/48/8.
        for (cin, cout, f) in [(64, 64, 96), (64, 64, 48), (64, 64, 8), (10, 10, 96)] {
            let pw: Vec<f32> = (0..cout * cin).map(val).collect();
            let b: Vec<f32> = (0..cout).map(|i| val(i + 7)).collect();
            let x: Vec<f32> = (0..cin * f).map(|i| val(i + 3)).collect();
            let (mut a, mut s) = (vec![0.0; cout * f], vec![0.0; cout * f]);
            k.pointwise_relu(&pw, &b, &x, cin, &mut a, cout);
            pointwise_relu(&pw, &b, &x, cin, &mut s, cout);
            for (p, q) in a.iter().zip(&s) {
                assert!((p - q).abs() < 1e-4, "pointwise {cin} {cout} {f}: {p} {q}");
            }
        }
        // Depthwise: langkah 1 dan 2, kt 2 dan 3.
        for (kt, f_in, stride) in [(3, 96, 1), (2, 32, 2), (2, 8, 1)] {
            let mut h = History::new(kt, 64 * f_in);
            for t in 0..kt {
                let fr: Vec<f32> = (0..64 * f_in).map(|i| val(i + 11 * t)).collect();
                h.push(&fr);
            }
            let w: Vec<f32> = (0..64 * kt * 3).map(val).collect();
            let f_out = f_in / stride;
            let (mut a, mut s) = (vec![0.0; 64 * f_out], vec![0.0; 64 * f_out]);
            k.conv_t3(&h, kt, 64, f_in, &w, stride, &mut a, 64);
            conv_t3(&h, kt, 64, f_in, &w, stride, &mut s, 64);
            for (p, q) in a.iter().zip(&s) {
                assert!((p - q).abs() < 1e-4, "conv_t3 {kt} {f_in} {stride}");
            }
        }
    }

    #[test]
    fn history_shifts_oldest_out() {
        let mut h = History::new(2, 2);
        h.push(&[1.0, 2.0]);
        h.push(&[3.0, 4.0]);
        assert_eq!(h.frame(0), &[1.0, 2.0]);
        assert_eq!(h.frame(1), &[3.0, 4.0]);
        h.push(&[5.0, 6.0]);
        assert_eq!(h.frame(0), &[3.0, 4.0]);
    }
}
