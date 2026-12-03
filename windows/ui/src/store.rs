//! Setelan aktif yang dibaca APO: `ProgramData\MicStudio\user\active.json`
//! (D42). Portabel, diuji di Linux dengan folder sementara.
//!
//! Jendela berjalan sebagai pengguna biasa. Folder `user` dibuat dan diberi
//! hak oleh pemasang (admin); jendela tidak pernah membuat folder itu
//! sendiri. Bila folder tidak ada, Mic Studio dianggap belum terpasang dan
//! perubahan tetap di memori (pratinjau).
//!
//! Pembacaan memakai aturan yang sama dengan APO (tanpa mengikuti tautan,
//! batas ukuran, parser ketat), sehingga yang ditampilkan sama dengan yang
//! diproses. Penulisan memakai berkas sementara baru lalu rename: APO tidak
//! pernah melihat berkas setengah jadi.

use std::io::ErrorKind;
use std::path::Path;

use preset::builtin::BuiltinPreset;
use preset::fsio::{read_limited_nofollow, write_new_then_rename};
use preset::schema::Preset;
use preset::settings::{parse_active, ActiveConfig, MAX_ACTIVE_BYTES};

/// Hasil membaca setelan aktif saat jendela dibuka.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// Berkas sah: inilah yang sedang diterapkan APO.
    Valid(ActiveConfig),
    /// Folder `user` tidak ada: Mic Studio belum terpasang.
    NotInstalled,
    /// Folder ada, tetapi berkas hilang, rusak, atau berupa tautan. APO
    /// menganggapnya efek mati (fail-open). Alasan untuk diagnosis.
    Unreadable(String),
    /// Akun ini tidak boleh membaca folder `user` (bukan akun yang diberi
    /// hak). APO tetap memakai setelan akun lain; jendela tidak tahu isinya.
    Denied,
}

/// Baca setelan aktif di `path` (`...\user\active.json`).
pub fn load(path: &Path) -> Loaded {
    if !dir_exists(path) {
        return Loaded::NotInstalled;
    }
    let bytes = match read_limited_nofollow(path, MAX_ACTIVE_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return Loaded::Denied,
        Err(e) => return Loaded::Unreadable(e.to_string()),
    };
    match parse_active(&bytes) {
        Ok(a) => Loaded::Valid(a),
        Err(e) => Loaded::Unreadable(e.to_string()),
    }
}

/// Kenapa penulisan gagal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// Folder `user` tidak ada (belum terpasang atau sudah dilepas).
    NotInstalled,
    /// Akun ini bukan akun yang diberi hak oleh pemasang (`--user-sid`).
    Denied,
    /// Nilai di luar rentang; tidak ada yang ditulis.
    Invalid(String),
    /// Galat lain dari sistem berkas.
    Io(String),
}

/// Tulis `cfg` ke `path`. Nilai divalidasi dulu; berkas lama tetap utuh
/// bila apa pun gagal.
pub fn save(path: &Path, cfg: &ActiveConfig) -> Result<(), SaveError> {
    let bytes = cfg
        .to_json()
        .map_err(|e| SaveError::Invalid(e.to_string()))?;
    if !dir_exists(path) {
        return Err(SaveError::NotInstalled);
    }
    write_new_then_rename(path, &bytes).map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => SaveError::Denied,
        ErrorKind::NotFound => SaveError::NotInstalled,
        _ => SaveError::Io(e.to_string()),
    })
}

fn dir_exists(path: &Path) -> bool {
    path.parent().is_some_and(Path::is_dir)
}

/// Indeks preset bawaan yang isinya sama persis dengan `p`, bila ada.
/// Preset bawaan yang sudah diubah slidernya tidak cocok lagi.
pub fn builtin_index(p: &Preset, builtins: &[BuiltinPreset]) -> Option<usize> {
    builtins.iter().position(|b| b.preset == *p)
}

/// Keadaan sambungan jendela ke APO, untuk bilah status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Perubahan terakhir sudah tertulis.
    Saved,
    /// Setelan aktif terbaca, belum ada perubahan.
    Loaded,
    /// Setelan aktif tidak terbaca; APO mematikan efek.
    Unreadable,
    NotInstalled,
    Denied,
    Error(String),
}

impl From<SaveError> for Link {
    fn from(e: SaveError) -> Self {
        match e {
            SaveError::NotInstalled => Link::NotInstalled,
            SaveError::Denied => Link::Denied,
            SaveError::Invalid(s) | SaveError::Io(s) => Link::Error(s),
        }
    }
}

impl Link {
    /// Teks bilah status dan apakah keadaannya baik (titik hijau).
    pub fn status(&self) -> (bool, String) {
        match self {
            Link::Saved | Link::Loaded => {
                (true, "Connected: changes are applied to the mic right away.".into())
            }
            Link::Unreadable => (
                false,
                "The active settings cannot be read, so effects are off. Change any setting to write them again."
                    .into(),
            ),
            Link::NotInstalled => (
                false,
                "Mic Studio is not installed: changes are a preview only and do not reach the mic."
                    .into(),
            ),
            Link::Denied => (
                false,
                "This Windows account is not allowed to change the mic settings. Ask an admin to reinstall Mic Studio for this account (MicStudio.exe --install --user-sid <SID of this account>)."
                    .into(),
            ),
            Link::Error(e) => (false, format!("Failed to save settings: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use preset::builtin::{builtin, builtin_presets};
    use preset::settings::Profile;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("micstudio-ui-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn cfg(id: &str, on: bool) -> ActiveConfig {
        ActiveConfig::new(builtin(id).unwrap().preset, on, Profile::Hemat)
    }

    #[test]
    fn missing_user_dir_is_not_installed_and_never_created() {
        let d = temp_dir("noinst");
        let path = d.join("user").join("active.json");
        assert_eq!(load(&path), Loaded::NotInstalled);
        assert_eq!(
            save(&path, &cfg("voice-boost", true)),
            Err(SaveError::NotInstalled)
        );
        assert!(!d.join("user").exists(), "jendela tidak membuat folder");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn save_then_load_roundtrips_and_matches_builtin() {
        let d = temp_dir("roundtrip");
        let user = d.join("user");
        std::fs::create_dir(&user).unwrap();
        let path = user.join("active.json");
        assert!(
            matches!(load(&path), Loaded::Unreadable(_)),
            "berkas belum ada"
        );

        let builtins = builtin_presets();
        for b in &builtins {
            let c = ActiveConfig::new(b.preset.clone(), true, Profile::Kualitas);
            save(&path, &c).unwrap();
            match load(&path) {
                Loaded::Valid(got) => {
                    assert_eq!(got, c, "{}", b.id);
                    assert_eq!(
                        builtin_index(&got.preset, &builtins).map(|i| builtins[i].id),
                        Some(b.id)
                    );
                }
                other => panic!("{}: {other:?}", b.id),
            }
        }
        // Hanya active.json; tidak ada berkas sementara yang tertinggal.
        let names: Vec<_> = std::fs::read_dir(&user)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["active.json"]);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn edited_builtin_no_longer_matches() {
        let builtins = builtin_presets();
        let mut p = builtin("voice-boost").unwrap().preset;
        p.gate.threshold_db -= 1.0;
        assert_eq!(builtin_index(&p, &builtins), None);
    }

    #[test]
    fn invalid_values_are_rejected_and_old_file_kept() {
        let d = temp_dir("invalid");
        let user = d.join("user");
        std::fs::create_dir(&user).unwrap();
        let path = user.join("active.json");
        let good = cfg("flat", false);
        save(&path, &good).unwrap();

        let mut bad = cfg("voice-boost", true);
        bad.preset.gain_db = 1000.0;
        assert!(matches!(save(&path, &bad), Err(SaveError::Invalid(_))));
        bad.preset.gain_db = f32::NAN;
        assert!(matches!(save(&path, &bad), Err(SaveError::Invalid(_))));
        assert_eq!(load(&path), Loaded::Valid(good));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn corrupt_file_is_unreadable_like_apo() {
        let d = temp_dir("corrupt");
        let user = d.join("user");
        std::fs::create_dir(&user).unwrap();
        let path = user.join("active.json");
        std::fs::write(&path, b"{rusak").unwrap();
        assert!(matches!(load(&path), Loaded::Unreadable(_)));
        std::fs::write(&path, vec![b' '; MAX_ACTIVE_BYTES + 1]).unwrap();
        assert!(matches!(load(&path), Loaded::Unreadable(_)));
        // Menulis setelan baru memperbaikinya.
        save(&path, &cfg("warm", true)).unwrap();
        assert!(matches!(load(&path), Loaded::Valid(_)));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn link_is_unreadable_and_save_replaces_link_not_target() {
        let d = temp_dir("link");
        let user = d.join("user");
        std::fs::create_dir(&user).unwrap();
        let target = d.join("target.json");
        let before = cfg("voice-boost", true).to_json().unwrap();
        std::fs::write(&target, &before).unwrap();
        let path = user.join("active.json");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        assert!(
            matches!(load(&path), Loaded::Unreadable(_)),
            "tautan ditolak"
        );

        save(&path, &cfg("flat", false)).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), before, "target utuh");
        assert!(!std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(load(&path), Loaded::Valid(cfg("flat", false)));
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Akun tanpa hak baca: ditampilkan sebagai ditolak, bukan "efek mati".
    #[cfg(unix)]
    #[test]
    fn unreadable_for_this_account_is_denied() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir("denied");
        let user = d.join("user");
        std::fs::create_dir(&user).unwrap();
        let path = user.join("active.json");
        save(&path, &cfg("warm", true)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root tetap bisa membaca; uji ini hanya berarti untuk akun biasa.
        if std::fs::read(&path).is_err() {
            assert_eq!(load(&path), Loaded::Denied);
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn status_text_is_honest() {
        assert!(Link::Saved.status().0);
        for l in [
            Link::NotInstalled,
            Link::Denied,
            Link::Unreadable,
            Link::Error("x".into()),
        ] {
            assert!(!l.status().0, "{l:?}");
        }
        assert_eq!(Link::from(SaveError::Denied), Link::Denied);
        assert!(Link::NotInstalled.status().1.contains("preview"));
    }
}
