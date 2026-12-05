//! Health check saat aplikasi mulai (PLAN.md, "Startup dan ketahanan"):
//! deteksi registrasi APO yang hilang (mis. setelah update driver), APO yang
//! dinonaktifkan otomatis, dan konfigurasi aktif yang rusak. Hanya membaca;
//! perbaikan dilakukan lewat tombol "Perbaiki" (aksi terpisah).

use std::io;

use micstudio_apo::ffi::{active_path, guard_path, GUARD_DIR};
use micstudio_apo::init_guard::{FileMarker, InitGuard};

use crate::install::{
    has_value, our_slot_clsid, our_slots, InstallState, Paths, Platform, EFX_PROCESSING_MODES,
    INSTALL_STATE_FILE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Belum pernah dipasang (bukan kesalahan).
    NotInstalled,
    /// Catatan pemasangan rusak.
    InstallStateCorrupt,
    /// Endpoint yang dipasangi tidak aktif (headset dicabut?).
    EndpointAbsent(String),
    /// Nilai EFX atau mode EFX hilang/berubah, mis. setelah update driver,
    /// atau dihapus pengguna biasa (FxProperties bisa ditulis tanpa admin).
    RegistrationMissing(String),
    /// CLSID MicStudio ada di endpoint lain (capture atau render). APO
    /// menolak dimuat di sana; bersihkan dengan `--uninstall` lalu `--install`.
    RegisteredOnOtherEndpoint(String),
    ComServerMissing,
    /// Penanda inisialisasi mematikan APO setelah kegagalan berulang.
    ApoDisabledByGuard,
    /// Folder penanda (`guard`) tidak ada: APO tidak bisa menulis penanda
    /// dan selalu bypass. Perbaiki dengan `--install`.
    GuardDirMissing,
    /// Format mic (rate, kanal) tidak bisa diproses APO: audio lewat tanpa
    /// efek (D49).
    FormatUnsupported {
        rate: u32,
        channels: u32,
    },
    /// `active.json` tidak ada atau rusak: APO berjalan bypass.
    ActiveConfigInvalid(String),
}

/// Nama mic tempat APO terpasang, untuk ditampilkan UI: endpoint di
/// `install.json` dicocokkan dengan endpoint capture yang aktif. `None` bila
/// belum terpasang, catatan rusak, atau endpoint itu tidak aktif.
pub fn installed_device_name<P: Platform>(
    platform: &P,
    paths: &Paths,
) -> io::Result<Option<String>> {
    let Some(id) = installed_endpoint_id(paths)? else {
        return Ok(None);
    };
    Ok(platform
        .capture_endpoints()?
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| e.friendly_name))
}

/// ID endpoint mic yang dipasangi menurut `install.json`, atau `None` bila
/// belum terpasang atau berkasnya rusak. Hanya baca.
pub fn installed_endpoint_id(paths: &Paths) -> io::Result<Option<String>> {
    match preset::fsio::read_limited(&paths.data_dir.join(INSTALL_STATE_FILE), 4096) {
        Ok(b) => Ok(InstallState::parse(&b).map(|s| s.endpoint_id)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn check<P: Platform>(platform: &P, paths: &Paths) -> io::Result<Vec<Issue>> {
    let mut issues = Vec::new();
    let state = match preset::fsio::read_limited(&paths.data_dir.join(INSTALL_STATE_FILE), 4096) {
        Ok(b) => match InstallState::parse(&b) {
            Some(s) => s,
            None => return Ok(vec![Issue::InstallStateCorrupt]),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![Issue::NotInstalled]),
        Err(e) => return Err(e),
    };
    if platform
        .capture_endpoints()?
        .iter()
        .any(|e| e.id == state.endpoint_id)
    {
        let fx = platform.read_fx(&state.endpoint_id)?;
        let ok = our_slot_clsid(&fx) == Some(state.clsid.as_str())
            && has_value(&fx, EFX_PROCESSING_MODES)
            && our_slots(&fx).len() == 1;
        if !ok {
            issues.push(Issue::RegistrationMissing(state.endpoint_id.clone()));
        }
        if let Some((rate, channels)) = platform.capture_format(&state.endpoint_id)? {
            if micstudio_apo::ffi::msapo_format_supported(rate, channels) != 1 {
                issues.push(Issue::FormatUnsupported { rate, channels });
            }
        }
    } else {
        issues.push(Issue::EndpointAbsent(state.endpoint_id.clone()));
    }
    for id in platform.all_endpoint_ids()? {
        if id != state.endpoint_id && !our_slots(&platform.read_fx(&id)?).is_empty() {
            issues.push(Issue::RegisteredOnOtherEndpoint(id));
        }
    }
    if !platform.com_registered(&state.clsid)? {
        issues.push(Issue::ComServerMissing);
    }
    let guard = InitGuard::new(FileMarker {
        path: guard_path(&paths.data_dir),
    });
    if !paths.data_dir.join(GUARD_DIR).is_dir() {
        issues.push(Issue::GuardDirMissing);
    } else if guard.is_disabled() {
        issues.push(Issue::ApoDisabledByGuard);
    }
    // Sama dengan APO: tanpa mengikuti tautan (folder pengguna, D42).
    let active = preset::fsio::read_limited_nofollow(
        &active_path(&paths.data_dir),
        preset::settings::MAX_ACTIVE_BYTES,
    )
    .ok();
    if let preset::ActiveDecision::Bypass(why) = preset::decide_active(active.as_deref()) {
        issues.push(Issue::ActiveConfigInvalid(why));
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::fake::FakePlatform;
    use crate::install::{install, Context};
    use backup::{BackupStore, DirStorage, FolderState};

    #[test]
    fn detects_lost_registration_and_guard() {
        let root = std::env::temp_dir().join(format!("micstudio-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths {
            data_dir: root.join("d"),
            backup_dir: root.join("d/b"),
            dll: root.join("x.dll"),
        };
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let mut p = FakePlatform::new(&[("ep1", "HyperX Cloud III")]);
        assert_eq!(check(&p, &paths).unwrap(), vec![Issue::NotInstalled]);
        assert_eq!(installed_device_name(&p, &paths).unwrap(), None);
        assert_eq!(installed_endpoint_id(&paths).unwrap(), None);

        let store = BackupStore::new(DirStorage::open(&paths.backup_dir).unwrap(), "0.1.0");
        let mut state = FolderState::new(&paths.data_dir).unwrap();
        install(
            &mut Context {
                platform: &mut p,
                backups: &store,
                state: &mut state,
                paths: &paths,
                clsid: micstudio_apo::clsid::CLSID_RELEASE,
                now_unix: 1,
            },
            None,
        )
        .unwrap();
        assert_eq!(check(&p, &paths).unwrap(), Vec::<Issue>::new());
        assert_eq!(
            installed_device_name(&p, &paths).unwrap().as_deref(),
            Some("HyperX Cloud III")
        );
        assert_eq!(
            installed_endpoint_id(&paths).unwrap().as_deref(),
            Some("ep1")
        );

        // Stereo 44,1 kHz diproses (D49); rate di luar daftar tidak.
        p.formats.insert("ep1".into(), (44_100, 2));
        assert_eq!(check(&p, &paths).unwrap(), Vec::<Issue>::new());
        p.formats.insert("ep1".into(), (47_000, 2));
        assert_eq!(
            check(&p, &paths).unwrap(),
            vec![Issue::FormatUnsupported {
                rate: 47_000,
                channels: 2
            }]
        );
        p.formats.clear();

        // CLSID kita ditulis pengguna biasa ke endpoint lain.
        p.others.push("render1".into());
        p.reg.insert(
            format!("ep:render1:{}", crate::install::OUR_FX_SLOT),
            micstudio_apo::clsid::CLSID_RELEASE.into(),
        );
        assert_eq!(
            check(&p, &paths).unwrap(),
            vec![Issue::RegisteredOnOtherEndpoint("render1".into())]
        );
        p.reg.retain(|k, _| !k.starts_with("ep:render1:"));

        // Update driver menghapus nilai FxProperties.
        p.reg
            .retain(|k, _| !k.contains(crate::install::OUR_FX_SLOT));
        std::fs::write(guard_path(&paths.data_dir), b"{rusak").unwrap();
        let issues = check(&p, &paths).unwrap();
        assert!(issues.contains(&Issue::RegistrationMissing("ep1".into())));
        assert!(issues.contains(&Issue::ApoDisabledByGuard));

        std::fs::remove_file(guard_path(&paths.data_dir)).unwrap();
        std::fs::remove_dir(paths.data_dir.join(GUARD_DIR)).unwrap();
        assert!(check(&p, &paths).unwrap().contains(&Issue::GuardDirMissing));

        p.endpoints.clear();
        assert!(check(&p, &paths)
            .unwrap()
            .contains(&Issue::EndpointAbsent("ep1".into())));
        assert_eq!(installed_device_name(&p, &paths).unwrap(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
