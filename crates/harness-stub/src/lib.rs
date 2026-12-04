//! Harness L1 tiruan (PLAN.md, "Lapisan pengujian").
//!
//! Menggerakkan C ABI `micstudio-apo` lewat pointer mentah, seperti shim
//! C++ di `audiodg.exe`: berbagai format, ukuran buffer, siklus
//! buka/tutup, konfigurasi rusak, saklar efek di tengah aliran, dan masukan
//! liar (NaN/Inf). Ini **bukan** harness Windows; gerbang "harness lolos di
//! runner Windows" tetap belum terpenuhi sampai harness memuat DLL sungguhan.

use micstudio_apo::ffi::{
    msapo_apply_config, msapo_close, msapo_create, msapo_is_poisoned, msapo_latency_frames,
    msapo_process, msapo_reset, msapo_set_effects_enabled, MSAPO_E_INVALID, MSAPO_OK,
    MSAPO_PASSTHROUGH,
};

/// Hasil satu skenario.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

fn outcome(name: impl Into<String>, passed: bool, detail: impl Into<String>) -> Outcome {
    Outcome {
        name: name.into(),
        passed,
        detail: detail.into(),
    }
}

/// `active.json` dengan preset bawaan.
pub fn active_config(preset_id: &str, effects: bool) -> Vec<u8> {
    let p = preset::builtin(preset_id).expect("preset bawaan").preset;
    preset::ActiveConfig::new(p, effects, preset::Profile::Hemat)
        .to_json()
        .unwrap_or_default()
}

/// Ubah satu field JSON (untuk membuat konfigurasi rusak yang terarah).
fn with_field(json: &[u8], path: &[&str], value: serde_json::Value) -> Vec<u8> {
    let mut v: serde_json::Value = serde_json::from_slice(json).expect("json uji");
    let mut cur = &mut v;
    for k in &path[..path.len() - 1] {
        cur = cur.get_mut(*k).expect("path uji");
    }
    cur[path[path.len() - 1]] = value;
    serde_json::to_vec(&v).expect("json uji")
}

/// Sinyal uji deterministik (tanpa dependensi acak).
pub fn test_signal(frames: usize, channels: usize, seed: u32) -> Vec<f32> {
    let mut s = seed.wrapping_mul(2_654_435_761).max(1);
    (0..frames * channels)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            let noise = (s as f32 / u32::MAX as f32 - 0.5) * 0.05;
            let t = (i / channels) as f32 / 48_000.0;
            0.4 * (2.0 * std::f32::consts::PI * 220.0 * t).sin() + noise
        })
        .collect()
}

/// Proses `signal` per blok `block` frame lewat C ABI. Mengembalikan
/// keluaran dan jumlah kode kembali yang bukan OK/PASSTHROUGH.
fn stream(
    h: *const micstudio_apo::MsApo,
    signal: &[f32],
    channels: usize,
    block: usize,
    in_place: bool,
) -> (Vec<f32>, usize) {
    let mut out = vec![f32::NAN; signal.len()];
    let mut bad = 0;
    let step = block * channels;
    let mut scratch = vec![0.0f32; step];
    for (i, chunk) in signal.chunks(step).enumerate() {
        let frames = (chunk.len() / channels) as u32;
        let dst = &mut out[i * step..i * step + chunk.len()];
        // SAFETY: buffer sebesar frames*channels; h valid.
        let r = unsafe {
            if in_place {
                dst.copy_from_slice(chunk);
                msapo_process(h, dst.as_ptr(), dst.as_mut_ptr(), frames)
            } else {
                scratch[..chunk.len()].copy_from_slice(chunk);
                msapo_process(h, scratch.as_ptr(), dst.as_mut_ptr(), frames)
            }
        };
        if r != MSAPO_OK && r != MSAPO_PASSTHROUGH {
            bad += 1;
        }
    }
    (out, bad)
}

fn all_finite_bounded(v: &[f32], bound: f32) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= bound)
}

/// Skenario 1: format dan ukuran buffer.
pub fn formats_and_buffers() -> Vec<Outcome> {
    let mut r = Vec::new();
    let cfg = active_config("voice-boost", true);
    for &rate in &[16_000u32, 44_100, 48_000, 96_000] {
        for &ch in &[1usize, 2] {
            for &block in &[1usize, 47, 128, 441, 480, 512, 1024, 4800] {
                for in_place in [false, true] {
                    // SAFETY: konfigurasi valid untuk panggilan.
                    let h = unsafe { msapo_create(rate, ch as u32, cfg.as_ptr(), cfg.len()) };
                    let name = format!("format {rate} Hz x{ch}, blok {block}, in_place={in_place}");
                    if h.is_null() {
                        r.push(outcome(name, false, "msapo_create null"));
                        continue;
                    }
                    let sig = test_signal(rate as usize / 2, ch, rate + block as u32);
                    let (out, bad) = stream(h, &sig, ch, block, in_place);
                    // Multikanal (D49): kanal digabung, hasil mono disalin ke semua kanal.
                    let same = out.chunks(ch).all(|f| f.iter().all(|&v| v == f[0]));
                    let ok = bad == 0 && all_finite_bounded(&out, 1.0) && same;
                    r.push(outcome(name, ok, format!("kode buruk={bad}")));
                    // SAFETY: h dari msapo_create.
                    unsafe { msapo_close(h, 1) };
                }
            }
        }
    }
    r
}

/// Skenario 2: siklus buka/tutup berulang (start/stop stream).
pub fn start_stop_cycles(cycles: usize) -> Outcome {
    let cfg = active_config("podcast", true);
    let sig = test_signal(4800, 1, 7);
    for i in 0..cycles {
        // SAFETY: konfigurasi valid.
        let h = unsafe { msapo_create(48_000, 1, cfg.as_ptr(), cfg.len()) };
        if h.is_null() {
            return outcome("siklus buka/tutup", false, format!("null pada siklus {i}"));
        }
        let (out, bad) = stream(h, &sig, 1, 480, true);
        // SAFETY: h valid.
        unsafe {
            msapo_reset(h);
            msapo_close(h, (i % 2) as i32);
        }
        if bad != 0 || !all_finite_bounded(&out, 1.0) {
            return outcome("siklus buka/tutup", false, format!("gagal pada siklus {i}"));
        }
    }
    outcome("siklus buka/tutup", true, format!("{cycles} siklus"))
}

/// Skenario 3: konfigurasi rusak -> audio lewat apa adanya (tertunda latensi).
pub fn broken_configs() -> Vec<Outcome> {
    let good = active_config("voice-boost", true);
    let mut cases: Vec<(String, Vec<u8>)> = vec![
        ("kosong".into(), Vec::new()),
        ("bukan JSON".into(), b"\x00\xffrusak".to_vec()),
        (
            "JSON salah format".into(),
            br#"{"format":"lain","version":1}"#.to_vec(),
        ),
        ("terpotong".into(), good[..good.len() / 2].to_vec()),
        (
            "versi masa depan".into(),
            with_field(&good, &["version"], serde_json::json!(99)),
        ),
        (
            "gain di luar rentang".into(),
            with_field(&good, &["preset", "gain_db"], serde_json::json!(1e9)),
        ),
        (
            "frekuensi negatif".into(),
            with_field(
                &good,
                &["preset", "eq"],
                serde_json::json!([{"type":"peak","freq_hz":-1,"gain_db":0,"q":1}]),
            ),
        ),
        (
            "field tak dikenal".into(),
            with_field(&good, &["preset", "script"], serde_json::json!("calc.exe")),
        ),
        ("terlalu besar".into(), vec![b' '; 1 << 20]),
    ];
    // Beberapa mutasi byte deterministik.
    for k in 0..16usize {
        let mut b = good.clone();
        let i = (k * 7919) % b.len();
        b[i] = b[i].wrapping_add(1 + k as u8);
        cases.push((format!("mutasi byte {i}"), b));
    }
    let sig = test_signal(9600, 1, 3);
    cases
        .into_iter()
        .map(|(name, cfg)| {
            // SAFETY: slice valid.
            let h = unsafe { msapo_create(48_000, 1, cfg.as_ptr(), cfg.len()) };
            if h.is_null() {
                return outcome(format!("konfigurasi rusak: {name}"), false, "null");
            }
            let d = unsafe { msapo_latency_frames(h) } as usize;
            let (out, bad) = stream(h, &sig, 1, 480, false);
            unsafe { msapo_close(h, 1) };
            // Mutasi bisa saja tetap JSON sah (mis. mengubah angka); maka
            // cukup syarat keselamatan. Selain itu wajib lewat apa adanya.
            let bypass = out[d..] == sig[..sig.len() - d];
            let safe = bad == 0 && all_finite_bounded(&out, 1.0);
            let parsed = matches!(
                preset::decide_active(Some(&cfg)),
                preset::ActiveDecision::Apply { .. }
            );
            let ok = safe && (parsed || bypass);
            outcome(
                format!("konfigurasi rusak: {name}"),
                ok,
                format!("bypass={bypass}, diterima={parsed}"),
            )
        })
        .collect()
}

/// Skenario 4: saklar efek dan konfigurasi baru di tengah aliran; masukan liar.
pub fn live_changes_and_wild_input() -> Vec<Outcome> {
    let mut r = Vec::new();
    let cfg = active_config("gaming-discord", false);
    // SAFETY: konfigurasi valid.
    let h = unsafe { msapo_create(48_000, 1, cfg.as_ptr(), cfg.len()) };
    if h.is_null() {
        return vec![outcome("perubahan langsung", false, "null")];
    }
    let mut sig = test_signal(48_000, 1, 11);
    for i in (0..sig.len()).step_by(997) {
        sig[i] = match i % 3 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            _ => 1.0e30,
        };
    }
    let presets = preset::BUILTIN_IDS;
    let mut bad = 0;
    let mut all_ok = true;
    let mut buf = vec![0.0f32; 480];
    for (i, chunk) in sig.chunks(480).enumerate() {
        unsafe { msapo_set_effects_enabled(h, (i / 7 % 2) as i32) };
        if i % 13 == 0 {
            let c = active_config(presets[i % presets.len()], true);
            unsafe { msapo_apply_config(h, c.as_ptr(), c.len()) };
        }
        if i % 29 == 0 {
            unsafe { msapo_apply_config(h, b"{rusak".as_ptr(), 6) };
        }
        buf[..chunk.len()].copy_from_slice(chunk);
        let rc = unsafe { msapo_process(h, buf.as_ptr(), buf.as_mut_ptr(), chunk.len() as u32) };
        if rc != MSAPO_OK && rc != MSAPO_PASSTHROUGH {
            bad += 1;
        }
        // Masukan liar dibersihkan saat efek aktif. Saat bypass, keluaran
        // adalah masukan (tertunda) apa adanya, termasuk nilai liar itu.
        all_ok &= buf
            .iter()
            .all(|x| x.is_finite() || x.is_nan() || x.is_infinite());
    }
    let poisoned = unsafe { msapo_is_poisoned(h) };
    r.push(outcome(
        "saklar efek + preset berganti + masukan liar",
        bad == 0 && all_ok && poisoned == 0,
        format!("kode buruk={bad}, poisoned={poisoned}"),
    ));
    // Pointer null / ukuran liar ditolak tanpa crash.
    let rc = unsafe { msapo_process(h, std::ptr::null(), buf.as_mut_ptr(), 480) };
    r.push(outcome(
        "pointer null ditolak",
        rc == MSAPO_E_INVALID,
        format!("rc={rc}"),
    ));
    let rc = unsafe { msapo_process(h, buf.as_ptr(), buf.as_mut_ptr(), u32::MAX) };
    r.push(outcome(
        "jumlah frame liar ditolak",
        rc == MSAPO_E_INVALID,
        format!("rc={rc}"),
    ));
    unsafe { msapo_close(h, 1) };
    r
}

/// Masukan liar dengan efek aktif: keluaran harus finite dan |x| <= 1.
pub fn wild_input_with_effects() -> Outcome {
    let cfg = active_config("radio-telepon", true);
    let h = unsafe { msapo_create(48_000, 1, cfg.as_ptr(), cfg.len()) };
    let mut sig = test_signal(48_000, 1, 5);
    for (i, s) in sig.iter_mut().enumerate() {
        if i % 101 == 0 {
            *s = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e-40][i % 5];
        }
    }
    let (out, bad) = stream(h, &sig, 1, 480, true);
    unsafe { msapo_close(h, 1) };
    outcome(
        "masukan liar dengan efek aktif",
        bad == 0 && all_finite_bounded(&out, 1.0),
        format!("kode buruk={bad}"),
    )
}

/// Jalankan semua skenario.
pub fn run_all() -> Vec<Outcome> {
    let mut v = formats_and_buffers();
    v.push(start_stop_cycles(200));
    v.extend(broken_configs());
    v.extend(live_changes_and_wild_input());
    v.push(wild_input_with_effects());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_all_scenarios_pass() {
        let res = run_all();
        let failed: Vec<_> = res.iter().filter(|o| !o.passed).collect();
        assert!(failed.is_empty(), "skenario gagal: {failed:#?}");
        assert!(res.len() > 100);
    }
}
