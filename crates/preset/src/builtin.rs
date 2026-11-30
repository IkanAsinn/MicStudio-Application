//! Sembilan preset bawaan sesuai tabel "Preset EQ bawaan" di PLAN.md.
//!
//! Angka-angka ini **titik awal** yang harus disetel dengan telinga dan mic
//! Cloud 3 (Fase 1), bukan nilai terukur. Preset bawaan tidak bisa diubah;
//! pengguna menduplikasinya menjadi preset sendiri.
//!
//! Pemetaan istilah dinamika di tabel ke angka (lihat DECISIONS.md):
//! - Gate sedang: ambang -50 dB; gate ketat: ambang -42 dB, release lebih cepat.
//! - Kompresor ringan: -18 dB, 2:1; sedang: -20 dB, 3:1; kuat: -26 dB, 6:1.
//! - "HP xx Hz" memakai blok high-pass rantai (12 dB/oktaf).
//! - De-esser (Podcast) belum ada di rantai inti; PLAN.md menundanya sampai
//!   rantai stabil. Podcast memakai potongan EQ di 7 kHz sebagai gantinya.

use crate::schema::{Band, BandType, Compressor, Gate, Preset};

/// Satu entri preset bawaan: id tetap (dipakai di berkas pengaturan) dan isi.
#[derive(Debug, Clone)]
pub struct BuiltinPreset {
    pub id: &'static str,
    pub description: &'static str,
    pub preset: Preset,
}

/// Urutan id sesuai urutan di UI.
pub const BUILTIN_IDS: [&str; 9] = [
    "flat",
    "voice-boost",
    "siaran",
    "podcast",
    "gaming-discord",
    "ruangan-berisik",
    "warm",
    "jernih",
    "radio-telepon",
];

fn band(kind: BandType, freq_hz: f32, gain_db: f32, q: f32) -> Band {
    Band {
        kind,
        freq_hz,
        gain_db,
        q,
    }
}

fn peak(f: f32, g: f32, q: f32) -> Band {
    band(BandType::Peak, f, g, q)
}

fn high_shelf(f: f32, g: f32) -> Band {
    band(BandType::HighShelf, f, g, core::f32::consts::FRAC_1_SQRT_2)
}

fn low_shelf(f: f32, g: f32) -> Band {
    band(BandType::LowShelf, f, g, core::f32::consts::FRAC_1_SQRT_2)
}

fn gate_medium() -> Gate {
    Gate {
        enabled: true,
        threshold_db: -50.0,
        ..Gate::default()
    }
}

fn gate_strict() -> Gate {
    Gate {
        enabled: true,
        threshold_db: -42.0,
        hysteresis_db: 4.0,
        hold_ms: 60.0,
        release_ms: 100.0,
        ..Gate::default()
    }
}

fn comp_light() -> Compressor {
    Compressor {
        enabled: true,
        threshold_db: -18.0,
        ratio: 2.0,
        attack_ms: 10.0,
        release_ms: 150.0,
        knee_db: 6.0,
        makeup_db: 1.0,
    }
}

fn comp_medium() -> Compressor {
    Compressor {
        enabled: true,
        threshold_db: -20.0,
        ratio: 3.0,
        attack_ms: 8.0,
        release_ms: 120.0,
        knee_db: 6.0,
        makeup_db: 2.0,
    }
}

fn comp_strong() -> Compressor {
    Compressor {
        enabled: true,
        threshold_db: -26.0,
        ratio: 6.0,
        attack_ms: 3.0,
        release_ms: 80.0,
        knee_db: 4.0,
        makeup_db: 5.0,
    }
}

fn base(name: &str, hp: Option<f32>) -> Preset {
    let mut p = Preset::neutral(name);
    if let Some(f) = hp {
        p.high_pass.enabled = true;
        p.high_pass.freq_hz = f;
    }
    p
}

/// Bangun daftar preset bawaan. Murni data; diuji agar selalu lolos validasi.
pub fn builtin_presets() -> Vec<BuiltinPreset> {
    let mut v = Vec::with_capacity(9);

    v.push(BuiltinPreset {
        id: "flat",
        description: "Tanpa perubahan, untuk membandingkan",
        preset: base("Flat", None),
    });

    let mut p = base("Voice Boost", Some(80.0));
    p.eq = vec![
        peak(300.0, -3.0, 1.2),
        peak(3500.0, 2.5, 1.0),
        high_shelf(10_000.0, 1.5),
    ];
    p.gate = gate_medium();
    p.compressor = comp_light();
    v.push(BuiltinPreset {
        id: "voice-boost",
        description: "Suara lebih hadir di Discord dan Teams",
        preset: p,
    });

    let mut p = base("Siaran", Some(80.0));
    p.eq = vec![
        low_shelf(120.0, 2.0),
        peak(300.0, -2.0, 1.0),
        peak(4000.0, 2.0, 1.0),
    ];
    p.compressor = comp_medium();
    v.push(BuiltinPreset {
        id: "siaran",
        description: "Suara penyiar yang hangat dan penuh",
        preset: p,
    });

    let mut p = base("Podcast", Some(70.0));
    p.eq = vec![
        peak(250.0, -2.5, 1.0),
        peak(3000.0, 1.5, 1.0),
        peak(7000.0, -2.0, 2.0),
    ];
    p.compressor = comp_medium();
    v.push(BuiltinPreset {
        id: "podcast",
        description: "Nyaman didengar lama, desis dikurangi",
        preset: p,
    });

    let mut p = base("Gaming/Discord", Some(100.0));
    p.eq = vec![peak(350.0, -2.0, 1.0), peak(3000.0, 3.0, 1.0)];
    p.gate = gate_medium();
    p.compressor = comp_light();
    v.push(BuiltinPreset {
        id: "gaming-discord",
        description: "Jelas di antara suara game",
        preset: p,
    });

    let mut p = base("Ruangan Berisik", Some(120.0));
    p.eq = vec![peak(300.0, -3.0, 1.0), peak(2500.0, 2.0, 1.0)];
    p.gate = gate_strict();
    p.noise.enabled = true;
    p.noise.strength = 1.0;
    v.push(BuiltinPreset {
        id: "ruangan-berisik",
        description: "Meredam kipas, AC, dan keyboard",
        preset: p,
    });

    let mut p = base("Warm", Some(70.0));
    p.eq = vec![
        low_shelf(200.0, 2.0),
        peak(4000.0, -1.5, 1.0),
        high_shelf(9000.0, -2.0),
    ];
    p.compressor = comp_light();
    v.push(BuiltinPreset {
        id: "warm",
        description: "Lembut dan tidak tajam",
        preset: p,
    });

    let mut p = base("Jernih", Some(90.0));
    p.eq = vec![
        peak(300.0, -2.0, 1.0),
        peak(5000.0, 3.0, 1.0),
        high_shelf(10_000.0, 2.0),
    ];
    p.compressor = comp_medium();
    v.push(BuiltinPreset {
        id: "jernih",
        description: "Artikulasi tajam untuk suara yang teredam",
        preset: p,
    });

    let mut p = base("Radio/Telepon", Some(300.0));
    p.eq = vec![band(
        BandType::LowPass,
        3400.0,
        0.0,
        core::f32::consts::FRAC_1_SQRT_2,
    )];
    p.compressor = comp_strong();
    v.push(BuiltinPreset {
        id: "radio-telepon",
        description: "Efek suara radio",
        preset: p,
    });

    v
}

/// Cari preset bawaan menurut id.
pub fn builtin(id: &str) -> Option<BuiltinPreset> {
    builtin_presets().into_iter().find(|b| b.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_presets_in_ui_order_and_all_valid() {
        let all = builtin_presets();
        assert_eq!(all.len(), 9);
        for (b, id) in all.iter().zip(BUILTIN_IDS) {
            assert_eq!(b.id, id);
            b.preset.validate().unwrap_or_else(|e| panic!("{id}: {e}"));
            // Ekspor lalu impor kembali menghasilkan isi yang sama.
            let bytes = b.preset.to_json().unwrap();
            assert_eq!(crate::schema::parse_preset(&bytes).unwrap(), b.preset);
        }
        let names: Vec<_> = all.iter().map(|b| b.preset.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Flat",
                "Voice Boost",
                "Siaran",
                "Podcast",
                "Gaming/Discord",
                "Ruangan Berisik",
                "Warm",
                "Jernih",
                "Radio/Telepon"
            ]
        );
    }

    #[test]
    fn flat_is_neutral() {
        let f = builtin("flat").unwrap().preset;
        let c = f.to_chain_params();
        assert_eq!(c, dsp_core::ChainParams::default());
    }

    #[test]
    fn voice_boost_matches_plan_table() {
        let p = builtin("voice-boost").unwrap().preset;
        assert!(p.high_pass.enabled && p.high_pass.freq_hz == 80.0);
        assert_eq!(p.eq[0], peak(300.0, -3.0, 1.2));
        assert_eq!(p.eq[1], peak(3500.0, 2.5, 1.0));
        assert_eq!(p.eq[2].kind, BandType::HighShelf);
        assert!(p.gate.enabled && p.compressor.enabled);
    }

    #[test]
    fn every_builtin_runs_through_dsp() {
        for b in builtin_presets() {
            let mut proc = dsp_core::Processor::new(48_000, dsp_core::NsProfile::Hemat).unwrap();
            proc.set_params(&b.preset.to_chain_params());
            proc.set_effects_enabled(true);
            let mut buf: Vec<f32> = (0..9600).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
            proc.process(&mut buf);
            assert!(
                buf.iter().all(|v| v.is_finite() && v.abs() <= 1.0),
                "{}",
                b.id
            );
        }
    }
}
