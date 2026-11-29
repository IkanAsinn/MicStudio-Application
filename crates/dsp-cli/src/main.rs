//! dsp-cli: alat pengembang Mic Studio.
//!
//! Alat ini berjalan di laptop/PC pengembang untuk memproses rekaman WAV
//! milik sendiri dan mendengarkan hasilnya. Bukan bagian aplikasi yang
//! dipasang; aplikasi dan APO tidak pernah menulis audio ke disk.

mod signals;

use std::path::Path;
use std::process::ExitCode;

use dsp_core::{ChainParams, NsProfile, Processor};
use signals::*;

const USAGE: &str = "\
dsp-cli - alat pengembang Mic Studio

PEMAKAIAN:
  dsp-cli process <masuk.wav> <keluar.wav> [--preset ID | --preset-file F]
                  [--bypass] [--ns-strength 0..1] [--no-ns]
  dsp-cli presets
  dsp-cli gen <voice-noisy|voice|noise|sweep|sine1k> <keluar.wav> [--seconds N]
  dsp-cli eval [--preset ID | --preset-file F]

process  Proses tiap kanal WAV (16/24/32-bit int atau 32-bit float) lewat
         rantai lengkap. Keluaran memakai format sampel yang sama, latensi
         sudah dikompensasi. Noise suppression hanya tersedia di 48 kHz.
presets  Daftar preset bawaan.
gen      Buat sinyal sintetis 48 kHz mono untuk uji.
eval     Metrik objektif dengan sinyal sintetis (BUKAN penilaian 'enak
         didengar'; itu butuh rekaman mic asli).
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("process") => cmd_process(&args[1..]),
        Some("presets") => cmd_presets(),
        Some("gen") => cmd_gen(&args[1..]),
        Some("eval") => cmd_eval(&args[1..]),
        Some("-h") | Some("--help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("perintah tidak dikenal: {other}\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("galat: {e}");
            ExitCode::FAILURE
        }
    }
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn load_params(args: &[String]) -> Result<(String, ChainParams), String> {
    if let Some(f) = opt(args, "--preset-file") {
        let bytes = preset::fsio::read_limited(Path::new(f), preset::schema::MAX_PRESET_BYTES)
            .map_err(|e| format!("{f}: {e}"))?;
        let p = preset::parse_preset(&bytes).map_err(|e| format!("{f}: {e}"))?;
        return Ok((p.name.clone(), p.to_chain_params()));
    }
    let id = opt(args, "--preset").unwrap_or("voice-boost");
    let b = preset::builtin(id).ok_or_else(|| {
        format!(
            "preset {id:?} tidak ada; pilihan: {}",
            preset::BUILTIN_IDS.join(", ")
        )
    })?;
    Ok((b.preset.name.clone(), b.preset.to_chain_params()))
}

fn cmd_presets() -> Result<(), String> {
    for b in preset::builtin_presets() {
        println!("{:<16} {:<16} {}", b.id, b.preset.name, b.description);
    }
    Ok(())
}

/// Proses satu kanal penuh dengan kompensasi latensi.
fn run_chain(
    input: &[f32],
    sr: u32,
    params: &ChainParams,
    effects: bool,
) -> Result<(Vec<f32>, Processor), String> {
    let mut p = Processor::new(sr, NsProfile::Hemat).map_err(|e| e.to_string())?;
    p.set_params(params);
    p.set_effects_enabled(effects);
    // Saat efek aktif, mulai langsung di keadaan aktif (tanpa fade-in).
    p.reset();
    let lat = p.latency();
    let mut buf = input.to_vec();
    buf.extend(std::iter::repeat_n(0.0, lat));
    for chunk in buf.chunks_mut(p.frame_size()) {
        p.process(chunk);
    }
    Ok((buf.split_off(lat), p))
}

fn cmd_process(args: &[String]) -> Result<(), String> {
    let (inp, out) = match (args.first(), args.get(1)) {
        (Some(a), Some(b)) if !a.starts_with("--") && !b.starts_with("--") => (a, b),
        _ => return Err(format!("butuh <masuk.wav> <keluar.wav>\n\n{USAGE}")),
    };
    if Path::new(inp) == Path::new(out) {
        return Err("berkas keluaran tidak boleh sama dengan masukan".into());
    }
    let (name, mut params) = load_params(args)?;
    if let Some(s) = opt(args, "--ns-strength") {
        params.noise.enabled = true;
        params.noise.strength = s.parse().map_err(|_| "nilai --ns-strength tidak sah")?;
    }
    if flag(args, "--no-ns") {
        params.noise.enabled = false;
    }
    let params = params.sanitized();
    let bypass = flag(args, "--bypass");

    let mut reader = hound::WavReader::open(inp).map_err(|e| format!("{inp}: {e}"))?;
    let spec = reader.spec();
    let ch = spec.channels as usize;
    if ch == 0 || ch > 8 {
        return Err(format!("jumlah kanal {ch} tidak didukung"));
    }
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?
        }
    };
    let frames = samples.len() / ch;
    let mut outputs = Vec::with_capacity(ch);
    let mut ns_name = None;
    for c in 0..ch {
        let chan: Vec<f32> = (0..frames).map(|i| samples[i * ch + c]).collect();
        let (o, p) = run_chain(&chan, spec.sample_rate, &params, !bypass)?;
        ns_name = p.suppressor_name();
        if c == 0 {
            eprintln!(
                "preset: {name} | {} Hz, {} kanal, {}-bit {:?} | latensi {} sampel ({:.1} ms, dikompensasi) | NS: {}",
                spec.sample_rate,
                ch,
                spec.bits_per_sample,
                spec.sample_format,
                p.latency(),
                p.latency() as f32 * 1000.0 / spec.sample_rate as f32,
                if params.noise.enabled { ns_name.unwrap_or("tidak tersedia di sample rate ini") } else { "mati" },
            );
        }
        outputs.push(o);
    }
    let _ = ns_name;

    let mut writer = hound::WavWriter::create(out, spec).map_err(|e| format!("{out}: {e}"))?;
    for i in 0..frames {
        for o in &outputs {
            let v = o[i].clamp(-1.0, 1.0);
            match spec.sample_format {
                hound::SampleFormat::Float => writer.write_sample(v),
                hound::SampleFormat::Int => {
                    let max = ((1u64 << (spec.bits_per_sample - 1)) - 1) as f32;
                    writer.write_sample((v * max).round() as i32)
                }
            }
            .map_err(|e| e.to_string())?;
        }
    }
    writer.finalize().map_err(|e| e.to_string())?;
    let in_rms = rms(&samples);
    let out_rms = rms(&outputs.concat());
    eprintln!(
        "selesai: {out} | level RMS masuk {:.1} dBFS, keluar {:.1} dBFS",
        db(in_rms),
        db(out_rms)
    );
    Ok(())
}

fn write_mono(path: &str, x: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SR,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &v in x {
        w.write_sample(v).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

fn cmd_gen(args: &[String]) -> Result<(), String> {
    let kind = args.first().ok_or("butuh jenis sinyal")?;
    let out = args.get(1).ok_or("butuh berkas keluaran")?;
    let secs: f32 = opt(args, "--seconds")
        .map(|s| s.parse::<f32>().map_err(|_| "nilai --seconds tidak sah"))
        .transpose()?
        .unwrap_or(5.0f32)
        .clamp(0.1, 600.0);
    let len = (secs * SR as f32) as usize;
    let x = match kind.as_str() {
        "voice" => synthetic_voice(len, -20.0),
        "noise" => room_noise(len, -50.0, 7),
        "voice-noisy" => {
            let v = synthetic_voice(len, -20.0);
            let n = room_noise(len, -50.0, 7);
            v.iter().zip(&n).map(|(a, b)| a + b).collect()
        }
        "sweep" => sweep(len, -12.0),
        "sine1k" => sine(1000.0, -12.0, len),
        other => return Err(format!("jenis sinyal tidak dikenal: {other}")),
    };
    write_mono(out, &x)?;
    eprintln!("ditulis {out} ({secs} s, 48 kHz mono float)");
    Ok(())
}

/// THD (%) dari keluaran sinus `f0` (harmonik 2..=5) di bagian tengah.
fn thd_percent(y: &[f32], f0: f32) -> f32 {
    let n = y.len();
    let seg = &y[n / 4..n * 3 / 4];
    let fund = goertzel(seg, f0);
    let harm: f32 = (2..=5)
        .map(|h| goertzel(seg, f0 * h as f32).powi(2))
        .sum::<f32>()
        .sqrt();
    if fund > 0.0 {
        harm / fund * 100.0
    } else {
        f32::NAN
    }
}

fn cmd_eval(args: &[String]) -> Result<(), String> {
    let (name, params) = load_params(args)?;
    let len = 10 * SR as usize;
    let voice = synthetic_voice(len, -20.0);
    let noise = room_noise(len, -50.0, 11);
    let noisy: Vec<f32> = voice.iter().zip(&noise).map(|(a, b)| a + b).collect();
    let speech = speech_segments(len);
    let gaps = gap_segments(len);

    println!("Evaluasi objektif: preset {name}");
    println!("Sinyal sintetis 48 kHz: suara buatan -20 dBFS RMS + noise ruangan -50 dBFS.");
    println!("Metrik ini tidak menilai 'enak didengar'; untuk itu butuh rekaman mic asli.\n");

    let mut variants = vec![("preset apa adanya", params)];
    let mut with_ns = params;
    with_ns.noise.enabled = true;
    with_ns.noise.strength = 1.0;
    if !params.noise.enabled {
        variants.push(("preset + RNNoise 100%", with_ns));
    }

    println!(
        "{:<24} {:>12} {:>12} {:>12} {:>10} {:>9}",
        "varian", "jeda masuk", "jeda keluar", "reduksi jeda", "bicara Δ", "puncak"
    );
    for (label, p) in &variants {
        let (y, _) = run_chain(&noisy, SR, p, true)?;
        let gap_in = rms_over(&noisy, &gaps);
        let gap_out = rms_over(&y, &gaps);
        let sp_in = rms_over(&noisy, &speech);
        let sp_out = rms_over(&y, &speech);
        let peak = y.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        println!(
            "{:<24} {:>9.1} dB {:>9.1} dB {:>9.1} dB {:>+7.1} dB {:>6.1} dB",
            label,
            db(gap_in),
            db(gap_out),
            db(gap_in) - db(gap_out),
            db(sp_out) - db(sp_in),
            db(peak),
        );
    }

    println!("\nDistorsi (THD harmonik 2-5) sinus -12 dBFS, efek aktif, NS mati:");
    let mut no_ns = params;
    no_ns.noise.enabled = false;
    for f in [100.0f32, 1000.0, 3000.0] {
        let x = sine(f, -12.0, SR as usize * 2);
        let (y, _) = run_chain(&x, SR, &no_ns, true)?;
        println!("  {f:>6.0} Hz: THD {:.3}%", thd_percent(&y, f));
    }
    let hot = sine(1000.0, -1.0, SR as usize * 2);
    let (y, _) = run_chain(&hot, SR, &no_ns, true)?;
    let peak = y.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    println!(
        "  1000 Hz -1 dBFS: THD {:.3}%, puncak keluar {:.2} dBFS",
        thd_percent(&y, 1000.0),
        db(peak)
    );

    let (_, p) = run_chain(&[0.0; 480], SR, &params, true)?;
    println!(
        "\nLatensi rantai: {} sampel ({:.1} ms; target PLAN.md < 30 ms)",
        p.latency(),
        p.latency() as f32 * 1000.0 / SR as f32
    );
    let (yb, _) = run_chain(&noisy, SR, &params, false)?;
    let identical = yb.iter().zip(&noisy).all(|(a, b)| a == b);
    println!(
        "Efek mati: keluaran identik bit-per-bit dengan masukan: {}",
        if identical { "ya" } else { "TIDAK" }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thd_of_clean_sine_is_tiny() {
        let x = sine(1000.0, -12.0, 48_000);
        assert!(thd_percent(&x, 1000.0) < 0.01);
    }

    #[test]
    fn bypass_chain_is_identity_after_compensation() {
        let x = synthetic_voice(48_000, -20.0);
        let (y, _) = run_chain(&x, SR, &ChainParams::default(), false).unwrap();
        assert_eq!(x, y);
    }

    #[test]
    fn gaps_and_speech_do_not_overlap() {
        let len = 10 * SR as usize;
        let sp = speech_segments(len);
        for &(gs, ge) in &gap_segments(len) {
            for &(s, e) in &sp {
                assert!(ge <= s || gs >= e);
            }
        }
    }

    #[test]
    fn noisy_room_preset_reduces_gap_noise() {
        let len = 4 * SR as usize;
        let voice = synthetic_voice(len, -20.0);
        let noise = room_noise(len, -50.0, 3);
        let x: Vec<f32> = voice.iter().zip(&noise).map(|(a, b)| a + b).collect();
        let p = preset::builtin("ruangan-berisik")
            .unwrap()
            .preset
            .to_chain_params();
        let (y, _) = run_chain(&x, SR, &p, true).unwrap();
        let gaps = gap_segments(len);
        let red = db(rms_over(&x, &gaps)) - db(rms_over(&y, &gaps));
        assert!(red > 20.0, "reduksi jeda {red:.1} dB");
    }
}
