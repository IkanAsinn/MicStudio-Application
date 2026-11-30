//! Tulis korpus awal fuzz untuk kontainer cadangan dan isinya.
//! `cargo run -p backup --example fuzz_seeds -- fuzz/seeds`
//!
//! - `backup_container/*.mss`: snapshot sah (checksum benar), dibuat lewat
//!   jalur produksi (`BackupStore::create`).
//! - `snapshot_items/*`: satu byte jenis + isi, untuk `validate_item`.
use std::path::PathBuf;

use backup::items::{ApoRegistration, MicGain, RegistryValue, REGISTRATION_FORMAT};
use backup::{BackupStore, DirStorage, FolderRegistry, FolderState, SnapshotKind, SystemState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::args().nth(1).ok_or("argumen: folder korpus")?);
    let c = root.join("backup_container");
    let it = root.join("snapshot_items");
    std::fs::create_dir_all(&c)?;
    std::fs::create_dir_all(&it)?;

    let tmp = std::env::temp_dir().join(format!("micstudio-seeds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut state = FolderState::new(&tmp.join("state"))?;
    let vb = preset::builtin("voice-boost").ok_or("preset hilang")?;
    let active = preset::ActiveConfig::new(vb.preset, true, preset::Profile::Hemat).to_json()?;
    state.write_item(backup::ItemKind::ActiveConfig, &active)?;
    state.write_item(
        backup::ItemKind::AppSettings,
        &preset::settings::AppSettings::default().to_json()?,
    )?;
    state.write_item(
        backup::ItemKind::MicGain,
        &serde_json::to_vec(&MicGain::new(0.7).ok_or("gain")?)?,
    )?;
    let reg_path = tmp.join("reg.json");
    std::fs::write(
        &reg_path,
        serde_json::to_vec(&ApoRegistration {
            format: REGISTRATION_FORMAT.into(),
            version: 1,
            endpoint_id: "{0.0.1.00000000}.{12345678-1234-1234-1234-123456789abc}".into(),
            values: vec![RegistryValue {
                name: "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7".into(),
                kind: "string".into(),
                data: "{c064b6b4-c9ee-4cd9-8158-1fe81d17868a}".into(),
            }],
        })?,
    )?;
    let registry = FolderRegistry::new(&reg_path);
    let store = BackupStore::new(DirStorage::open(&tmp.join("b"))?, "0.1.0");

    let empty_state = FolderState::new(&tmp.join("empty"))?;
    let empty_reg = FolderRegistry::new(&tmp.join("tidak-ada.json"));
    let pairs: [(&dyn SystemState, &FolderRegistry); 2] =
        [(&state, &registry), (&empty_state, &empty_reg)];
    for (i, (st, rg)) in pairs.into_iter().enumerate() {
        let name = store.create(st, rg, SnapshotKind::Manual, "benih fuzz", 1_700_000_000)?;
        let bytes = std::fs::read(tmp.join("b").join(&name))?;
        std::fs::write(c.join(format!("snapshot-{i}.mss")), &bytes)?;
        for (k, d) in backup::container::decode(&bytes)? {
            let mut seed = vec![k as u8];
            seed.extend_from_slice(&d);
            std::fs::write(it.join(format!("{i}-{k:?}")), seed)?;
        }
    }
    std::fs::remove_dir_all(&tmp)?;
    Ok(())
}
