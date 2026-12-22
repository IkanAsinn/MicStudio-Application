//! Health check saat aplikasi mulai (PLAN.md, "Startup dan ketahanan"):
//! deteksi registrasi APO yang hilang (mis. setelah update driver), APO yang
//! dinonaktifkan otomatis, dan konfigurasi aktif yang rusak. Hanya membaca;
//! perbaikan dilakukan lewat tombol "Perbaiki" (aksi terpisah).

use std::io;

use micstudio_apo::ffi::{active_path, guard_path, GUARD_DIR};
use micstudio_apo::init_guard::{FileMarker, InitGuard};

use crate::install::{
    foreign_slots, has_value, our_slot_clsid, our_slots, preflight, recorded_ids, Endpoint,
    InstallError, InstallState, Paths, Platform, EFX_PROCESSING_MODES, INSTALL_STATE_FILE,
};
use micstudio_apo::install_state::MAX_INSTALL_STATE_BYTES;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// Belum pernah dipasang (bukan kesalahan).
    NotInstalled,
    /// Catatan pemasangan rusak.
    InstallStateCorrupt,
    /// Tidak satu pun mic yang dipasangi tersambung (headset dicabut?). Satu
    /// entri per mic. Mic yang dicabut saat mic lain tersambung bukan masalah.
    EndpointAbsent(String),
    /// Nilai EFX atau mode EFX hilang/berubah, mis. setelah update driver,
    /// atau dihapus pengguna biasa (FxProperties bisa ditulis tanpa admin).
    RegistrationMissing(String),
    /// CLSID MicStudio ada di endpoint lain (capture atau render). APO
    /// menolak dimuat di sana; bersihkan dengan `--uninstall --endpoint`.
    RegisteredOnOtherEndpoint(String),
    /// "Audio enhancements" mic ini Off di pengaturan Windows: efek MicStudio
    /// terdaftar tetapi tidak dimuat.
    EnhancementsOff(String),
    ComServerMissing,
    /// Penanda inisialisasi mematikan APO setelah kegagalan berulang.
    ApoDisabledByGuard,
    /// Folder penanda (`guard`) tidak ada: APO tidak bisa menulis penanda
    /// dan selalu bypass. Perbaiki dengan `--install`.
    GuardDirMissing,
    /// Format mic (rate, kanal) tidak bisa diproses APO: audio lewat tanpa
    /// efek (D49).
    FormatUnsupported {
        id: String,
        name: String,
        rate: u32,
        channels: u32,
    },
    /// `active.json` tidak ada atau rusak: APO berjalan bypass.
    ActiveConfigInvalid(String),
}

/// `install.json`: `Ok(None)` belum terpasang, `Ok(Some(None))` rusak.
fn read_state(paths: &Paths) -> io::Result<Option<Option<InstallState>>> {
    match preset::fsio::read_limited(
        &paths.data_dir.join(INSTALL_STATE_FILE),
        MAX_INSTALL_STATE_BYTES,
    ) {
        Ok(b) => Ok(Some(InstallState::parse(&b))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Bisa tidaknya MicStudio ditambahkan ke mic default Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddMic {
    Possible,
    /// Mic sudah memakai efek lain (mis. dari pabrikan laptop).
    ForeignEffect,
    /// Alasan lain dari [`preflight`].
    Refused(String),
}

/// Mic yang dipasangi dibanding mic yang sedang dipakai Windows (D62).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mics {
    pub installed: bool,
    /// Mic yang dipasangi dan sedang tersambung; mic default Windows
    /// diutamakan. Inilah yang ditampilkan, diukur, dan diatur gain-nya.
    pub current: Option<Endpoint>,
    /// Nama mic yang dipasangi tetapi tidak tersambung (bila terbaca).
    pub unplugged: Vec<String>,
    /// Mic default Windows, bila MicStudio tidak terpasang di sana.
    pub uncovered_default: Option<(Endpoint, AddMic)>,
}

/// Hanya membaca; `clsid` = CLSID profil build ini.
pub fn mics<P: Platform>(platform: &P, paths: &Paths, clsid: &str) -> io::Result<Mics> {
    let Some(state) = read_state(paths)?.flatten() else {
        return Ok(Mics::default());
    };
    let active = platform.capture_endpoints()?;
    let default = platform
        .default_capture_endpoint()?
        .and_then(|id| active.iter().find(|e| e.id == id));
    let current = default
        .filter(|e| state.endpoint(&e.id).is_some())
        .or_else(|| active.iter().find(|e| state.endpoint(&e.id).is_some()))
        .cloned();
    let unplugged = state
        .endpoints
        .iter()
        .filter(|e| !active.iter().any(|a| a.id.eq_ignore_ascii_case(&e.id)))
        .filter_map(|e| platform.endpoint_name(&e.id).ok().flatten())
        .collect();
    let uncovered_default = match default {
        Some(e) if state.endpoint(&e.id).is_none() => {
            let fx = platform.read_fx(&e.id)?;
            let add = if !foreign_slots(&fx).is_empty() {
                AddMic::ForeignEffect
            } else {
                match preflight(platform, Some(&e.id), &recorded_ids(Some(&state)), clsid) {
                    Ok(_) => AddMic::Possible,
                    Err(InstallError::Io(e)) => return Err(e),
                    Err(e) => AddMic::Refused(e.to_string()),
                }
            };
            Some((e.clone(), add))
        }
        _ => None,
    };
    Ok(Mics {
        installed: true,
        current,
        unplugged,
        uncovered_default,
    })
}

pub fn check<P: Platform>(platform: &P, paths: &Paths) -> io::Result<Vec<Issue>> {
    let mut issues = Vec::new();
    let state = match read_state(paths)? {
        Some(Some(s)) => s,
        Some(None) => return Ok(vec![Issue::InstallStateCorrupt]),
        None => return Ok(vec![Issue::NotInstalled]),
    };
    let active = platform.capture_endpoints()?;
    let (connected, absent): (Vec<_>, Vec<_>) = state
        .endpoints
        .iter()
        .map(|e| &e.id)
        .partition(|id| active.iter().any(|a| a.id.eq_ignore_ascii_case(id)));
    if connected.is_empty() {
        issues.extend(absent.into_iter().cloned().map(Issue::EndpointAbsent));
    }
    for id in connected {
        let fx = platform.read_fx(id)?;
        let ok = our_slot_clsid(&fx) == Some(state.clsid.as_str())
            && has_value(&fx, EFX_PROCESSING_MODES)
            && our_slots(&fx).len() == 1;
        if !ok {
            issues.push(Issue::RegistrationMissing(id.clone()));
        }
        if platform.enhancements_off(id)? {
            issues.push(Issue::EnhancementsOff(id.clone()));
        }
        if let Some((rate, channels)) = platform.capture_format(id)? {
            if micstudio_apo::ffi::msapo_format_supported(rate, channels) != 1 {
                let name = active
                    .iter()
                    .find(|a| a.id.eq_ignore_ascii_case(id))
                    .map_or_else(String::new, |a| a.friendly_name.clone());
                issues.push(Issue::FormatUnsupported {
                    id: id.clone(),
                    name,
                    rate,
                    channels,
                });
            }
        }
    }
    for id in platform.all_endpoint_ids()? {
        if state.endpoint(&id).is_none() && !our_slots(&platform.read_fx(&id)?).is_empty() {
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
        let clsid = micstudio_apo::clsid::CLSID_RELEASE;
        assert_eq!(mics(&p, &paths, clsid).unwrap(), Mics::default());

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
        let m = mics(&p, &paths, clsid).unwrap();
        assert_eq!(m.current.unwrap().friendly_name, "HyperX Cloud III");
        assert_eq!(m.uncovered_default, None);

        // Audio enhancements Off di pengaturan Windows.
        p.enhancements_off.push("ep1".into());
        assert_eq!(
            check(&p, &paths).unwrap(),
            vec![Issue::EnhancementsOff("ep1".into())]
        );
        p.enhancements_off.clear();

        // Stereo 44,1 kHz diproses (D49); rate di luar daftar tidak.
        p.formats.insert("ep1".into(), (44_100, 2));
        assert_eq!(check(&p, &paths).unwrap(), Vec::<Issue>::new());
        p.formats.insert("ep1".into(), (47_000, 2));
        assert_eq!(
            check(&p, &paths).unwrap(),
            vec![Issue::FormatUnsupported {
                id: "ep1".into(),
                name: "HyperX Cloud III".into(),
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
        assert_eq!(mics(&p, &paths, clsid).unwrap().current, None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Laporan pengguna 2026-12-22: MicStudio terpasang di HyperX, lalu
    /// headset diganti EarPods.
    #[test]
    fn swapping_headsets_is_explained_then_covered() {
        let root = std::env::temp_dir().join(format!("micstudio-mics-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths {
            data_dir: root.join("d"),
            backup_dir: root.join("d/b"),
            dll: root.join("x.dll"),
        };
        std::fs::create_dir_all(&paths.data_dir).unwrap();
        let clsid = micstudio_apo::clsid::CLSID_RELEASE;
        let store = BackupStore::new(DirStorage::open(&paths.backup_dir).unwrap(), "0.1.0");
        let add = |p: &mut FakePlatform, ep: Option<&str>| {
            let mut state = FolderState::new(&paths.data_dir).unwrap();
            install(
                &mut Context {
                    platform: p,
                    backups: &store,
                    state: &mut state,
                    paths: &paths,
                    clsid,
                    now_unix: 1,
                },
                ep,
            )
            .unwrap();
        };
        let mut p = FakePlatform::new(&[("hx", "HyperX"), ("ear", "EarPods"), ("rt", "Realtek")]);
        add(&mut p, None);

        // HyperX dicabut, Windows pindah ke EarPods.
        let hx = p.endpoints.remove(0);
        p.others.push("hx".into());
        p.default = Some("ear".into());
        assert_eq!(
            check(&p, &paths).unwrap(),
            vec![Issue::EndpointAbsent("hx".into())]
        );
        let m = mics(&p, &paths, clsid).unwrap();
        assert_eq!(m.current, None);
        let (e, a) = m.uncovered_default.unwrap();
        assert_eq!((e.id.as_str(), a), ("ear", AddMic::Possible));

        // Mic laptop dengan efek pabrikan tidak ditawarkan.
        p.default = Some("rt".into());
        p.reg.insert(
            format!("ep:rt:{}", crate::install::FX_COMPOSITE_MODE_EFFECT_CLSID),
            "{vendor}".into(),
        );
        let m = mics(&p, &paths, clsid).unwrap();
        assert_eq!(m.uncovered_default.unwrap().1, AddMic::ForeignEffect);

        // EarPods ditambahkan: semua hijau walau HyperX masih dicabut.
        p.default = Some("ear".into());
        add(&mut p, Some("ear"));
        assert_eq!(check(&p, &paths).unwrap(), Vec::<Issue>::new());
        let m = mics(&p, &paths, clsid).unwrap();
        assert_eq!(m.current.unwrap().id, "ear");
        assert_eq!(m.uncovered_default, None);

        // Keduanya tersambung: mic default Windows yang dipakai.
        p.others.clear();
        p.endpoints.insert(0, hx);
        assert_eq!(mics(&p, &paths, clsid).unwrap().current.unwrap().id, "ear");
        p.default = Some("hx".into());
        assert_eq!(mics(&p, &paths, clsid).unwrap().current.unwrap().id, "hx");
        assert_eq!(check(&p, &paths).unwrap(), Vec::<Issue>::new());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
