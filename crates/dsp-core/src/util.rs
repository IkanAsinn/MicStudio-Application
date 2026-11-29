//! Fungsi bantu numerik. Semua fungsi di sini aman untuk jalur audio:
//! tanpa alokasi, tanpa panic, dan tahan NaN/Inf.

/// Batas mutlak sampel masukan setelah sanitasi. Sinyal float yang sah ada di
/// [-1, 1]; ruang kepala ini menjaga sinyal yang sedikit melewati 0 dBFS tetap
/// utuh, tetapi memotong nilai liar yang bisa merusak state filter.
pub const INPUT_ABS_LIMIT: f32 = 4.0;

/// Nilai di bawah ini dianggap denormal/terlalu kecil dan di-flush ke nol.
pub const DENORMAL_THRESHOLD: f32 = 1.0e-20;

/// Ubah dB ke faktor linear.
#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    // 10^(db/20) = e^(db * ln(10)/20)
    (db * 0.115_129_255).exp()
}

/// Ubah faktor linear ke dB. Nilai <= 0 menghasilkan -200 dB (bukan -inf).
#[inline]
pub fn lin_to_db(lin: f32) -> f32 {
    if lin > 1.0e-10 {
        20.0 * lin.log10()
    } else {
        -200.0
    }
}

/// Ganti NaN/Inf dengan 0 dan batasi ke [-INPUT_ABS_LIMIT, INPUT_ABS_LIMIT].
#[inline]
pub fn sanitize_sample(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(-INPUT_ABS_LIMIT, INPUT_ABS_LIMIT)
    } else {
        0.0
    }
}

/// Flush nilai denormal (dan nilai sangat kecil) ke nol.
#[inline]
pub fn flush_denormal(x: f32) -> f32 {
    if x.abs() < DENORMAL_THRESHOLD {
        0.0
    } else {
        x
    }
}

/// Clamp nilai parameter; NaN diganti `fallback`.
#[inline]
pub fn clamp_or(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if x.is_nan() {
        fallback
    } else {
        x.clamp(lo, hi)
    }
}

/// Koefisien one-pole untuk konstanta waktu `ms` pada `sample_rate`.
/// Menghasilkan nilai di [0, 1): 0 berarti langsung (tanpa smoothing).
#[inline]
pub fn time_coef(ms: f32, sample_rate: f32) -> f32 {
    let samples = ms * 0.001 * sample_rate;
    if samples.is_finite() && samples > 1.0e-3 {
        (-1.0 / samples).exp()
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_roundtrip() {
        for db in [-60.0f32, -12.0, -6.0, 0.0, 6.0, 12.0] {
            let back = lin_to_db(db_to_lin(db));
            assert!((back - db).abs() < 1e-3, "{db} -> {back}");
        }
        assert!((db_to_lin(-6.0206) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn lin_to_db_handles_zero_and_nan() {
        assert_eq!(lin_to_db(0.0), -200.0);
        assert_eq!(lin_to_db(-1.0), -200.0);
        assert_eq!(lin_to_db(f32::NAN), -200.0);
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_sample(f32::NAN), 0.0);
        assert_eq!(sanitize_sample(f32::INFINITY), 0.0);
        assert_eq!(sanitize_sample(f32::NEG_INFINITY), 0.0);
        assert_eq!(sanitize_sample(100.0), INPUT_ABS_LIMIT);
        assert_eq!(sanitize_sample(-100.0), -INPUT_ABS_LIMIT);
        assert_eq!(sanitize_sample(0.5), 0.5);
    }

    #[test]
    fn denormal_flush() {
        assert_eq!(flush_denormal(1.0e-30), 0.0);
        assert_eq!(flush_denormal(f32::MIN_POSITIVE / 2.0), 0.0);
        assert_eq!(flush_denormal(0.25), 0.25);
    }

    #[test]
    fn clamp_or_nan() {
        assert_eq!(clamp_or(f32::NAN, 0.0, 1.0, 0.5), 0.5);
        assert_eq!(clamp_or(f32::INFINITY, 0.0, 1.0, 0.5), 1.0);
        assert_eq!(clamp_or(-3.0, 0.0, 1.0, 0.5), 0.0);
    }

    #[test]
    fn time_coef_range() {
        assert_eq!(time_coef(0.0, 48_000.0), 0.0);
        assert_eq!(time_coef(f32::NAN, 48_000.0), 0.0);
        let c = time_coef(10.0, 48_000.0);
        assert!(c > 0.99 && c < 1.0);
    }
}
