//! Alat pengembang: proses WAV mono 48 kHz dengan prototipe DFN3-LL dan ukur
//! waktu proses. Keluaran sejajar masukan (tunda STFT dikompensasi, sama
//! dengan `deep-filter -D`).
//!
//! `cargo run --release -p dfn --example enhance -- <bobot.msdfn> <masuk.wav> <keluar.wav>`

use std::sync::Arc;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 4 {
        eprintln!("pemakaian: enhance <bobot.msdfn> <masuk.wav> <keluar.wav>");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&a[1]).expect("baca bobot");
    let w = dfn::Weights::parse(&bytes).expect("bobot tidak sah");
    let mut r = hound::WavReader::open(&a[2]).expect("buka WAV");
    let spec = r.spec();
    assert_eq!(spec.sample_rate, dfn::SAMPLE_RATE, "harus 48 kHz");
    assert_eq!(spec.channels, 1, "harus mono");
    let x: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().map(|s| s.unwrap()).collect(),
        hound::SampleFormat::Int => {
            let k = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.unwrap() as f32 * k).collect()
        }
    };
    let m = match std::env::var("DFN_PRECISION").as_deref() {
        Ok("f32") => dfn::Model::with_precision(w, dfn::Precision::F32),
        Ok("f16") => dfn::Model::with_precision(w, dfn::Precision::F16),
        Ok("i8") => dfn::Model::with_precision(w, dfn::Precision::I8),
        _ => dfn::Model::new(w),
    };
    let mut d = dfn::Dfn::new(Arc::new(m));
    eprintln!("presisi {:?}", d.precision());
    let frames = x.len() / dfn::HOP;
    let mut y = vec![0.0f32; frames * dfn::HOP];
    let t0 = Instant::now();
    let mut worst = 0.0f64;
    for (i, o) in x.chunks_exact(dfn::HOP).zip(y.chunks_exact_mut(dfn::HOP)) {
        let t = Instant::now();
        d.process(i, o);
        worst = worst.max(t.elapsed().as_secs_f64());
    }
    let el = t0.elapsed().as_secs_f64();
    let audio = x.len() as f64 / dfn::SAMPLE_RATE as f64;
    eprintln!(
        "{:.1} s audio dalam {:.2} s: RTF {:.3} ({:.1}% satu core), bingkai terlama {:.2} ms",
        audio,
        el,
        el / audio,
        100.0 * el / audio,
        worst * 1000.0
    );
    #[cfg(feature = "profile")]
    {
        let t = d.timings;
        eprintln!(
            "encoder {:.1}%, decoder ERB {:.1}%, decoder DF {:.1}%, lain {:.1}% (persen satu core)",
            100.0 * t[0] / audio,
            100.0 * t[1] / audio,
            100.0 * t[2] / audio,
            100.0 * (t[3] - t[0] - t[1] - t[2]) / audio
        );
        let names = [
            "fitur",
            "konv enc",
            "emb+GRU enc",
            "GRU ERB",
            "konv ERB",
            "GRU DF",
            "convp DF",
        ];
        for (n, v) in names.iter().zip(d.detail) {
            eprint!("{n} {:.2}%  ", 100.0 * v / audio);
        }
        eprintln!();
    }
    let out = &y[dfn::LATENCY.min(y.len())..];
    let ws = hound::WavSpec {
        channels: 1,
        sample_rate: dfn::SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wr = hound::WavWriter::create(&a[3], ws).expect("tulis WAV");
    for &v in out {
        wr.write_sample(v).unwrap();
    }
    wr.finalize().unwrap();
}
