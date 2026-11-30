//! Health check saat aplikasi mulai (PLAN.md, "Startup dan ketahanan"):
//! deteksi registrasi APO yang hilang (mis. setelah update driver), APO yang
//! dinonaktifkan otomatis, dan konfigurasi aktif yang rusak. Hanya membaca;
//! perbaikan dilakukan lewat tombol "Perbaiki" (aksi terpisah).

use std::io;

use micstudio_apo::ffi::{guard_path, ACTIVE_FILE, GUARD_DIR};
use micstudio_apo::init_guard::{FileMarker, InitGuard};

use crate::install::{InstallState, Paths, Platform, FX_ENDPOINT_EFFECT_CLSID, INSTALL_STATE_FILE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Belum pernah dipasang (bukan kesalahan).
    NotInstalled,
    /// Catatan pemasangan rusak.
    InstallStateCorrupt,
    /// Endpoint yang dipasangi tidak aktif (headset dicabut?).
    EndpointAbsent(String),
    /// Nilai FxProperties hilang/berubah, mis. setelah update driver.
    RegistrationMissing(String),
    ComServerMissing,
    /// Penanda inisialisasi mematikan APO setelah kegagalan berulang.
    ApoDisabledByGuard,
    /// Folder penanda (`guard`) tidak ada: APO tidak bisa menulis penanda
    /// dan selalu bypass. Perbaiki dengan `--install`.
    GuardDirMissing,
    /// `active.json` tidak ada atau rusak: APO berjalan bypass.
    ActiveConfigInvalid(String),
}

pub fn check<P: Platform>(platform: &P, paths: &Paths) -> io::Result<Vec<Issue>> {
    let mut issues = Vec::new();
    let state = match preset::fsio::read_limited(&paths.data_dir.join(INSTALL_STATE_FILE), 4096) {
        Ok(b) => match InstallState::parse_bytes(&b) {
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
        let ok = fx
            .iter()
            .any(|v| v.name == FX_ENDPOINT_EFFECT_CLSID && v.data == state.clsid);
        if !ok {
            issues.push(Issue::RegistrationMissing(state.endpoint_id.clone()));
        }
    } else {
        issues.push(Issue::EndpointAbsent(state.endpoint_id.clone()));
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
    let active = preset::fsio::read_limited(
        &paths.data_dir.join(ACTIVE_FILE),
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

        // Update driver menghapus nilai FxProperties.
        p.reg.retain(|k, _| !k.contains(FX_ENDPOINT_EFFECT_CLSID));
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
        std::fs::remove_dir_all(&root).unwrap();
    }
}
