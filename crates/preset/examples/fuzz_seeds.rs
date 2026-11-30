//! Tulis korpus awal fuzz (preset bawaan, active.json, pengaturan default).
//! `cargo run -p preset --example fuzz_seeds -- fuzz/seeds`
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args().nth(1).ok_or("argumen: folder korpus")?);
    let p = root.join("preset_parse");
    let s = root.join("settings_parse");
    std::fs::create_dir_all(&p)?;
    std::fs::create_dir_all(&s)?;
    for b in preset::builtin_presets() {
        std::fs::write(p.join(format!("{}.json", b.id)), b.preset.to_json()?)?;
        let a = preset::ActiveConfig::new(b.preset, true, preset::Profile::Hemat);
        std::fs::write(s.join(format!("active-{}.json", b.id)), a.to_json()?)?;
    }
    std::fs::write(
        s.join("settings.json"),
        preset::settings::AppSettings::default().to_json()?,
    )?;
    Ok(())
}
