//! Lokasi berkas aplikasi.
//!
//! Windows (BELUM DIUJI DI WINDOWS): `ProgramData\MicStudio` (known folder) untuk data
//! yang dibaca APO (`audiodg.exe` tidak bisa membaca profil pengguna), dan
//! DLL APO di `ProgramFiles\MicStudio` (known folder). ACL folder data diatur
//! oleh `win::secure_dir` sebelum dipakai.
//!
//! Nama DLL berbeda untuk profil debug dan rilis, sama seperti CLSID-nya
//! (`shim/CMakeLists.txt`). Aplikasi debug hanya mau mendaftarkan DLL debug,
//! sehingga CLSID yang ditulis ke registry selalu cocok dengan DLL-nya.

use std::path::Path;

use crate::install::Paths;

pub const APP_DIR_NAME: &str = "MicStudio";
pub const BACKUP_DIR_NAME: &str = "backups";
/// Nama DLL APO untuk profil build saat ini.
pub const DLL_NAME: &str = if cfg!(debug_assertions) {
    DLL_NAME_DEBUG
} else {
    DLL_NAME_RELEASE
};
pub const DLL_NAME_RELEASE: &str = "MicStudioApo.dll";
pub const DLL_NAME_DEBUG: &str = "MicStudioApo-debug.dll";
/// Jendela dan tray; disalin pemasang ke samping DLL, tujuan shortcut (D51).
pub const WINDOW_EXE_NAME: &str = "MicStudioUi.exe";

/// Bangun [`Paths`] dari folder dasar (`ProgramData` dan `ProgramFiles`).
pub fn paths_from(program_data: &Path, program_files: &Path) -> Paths {
    let data_dir = program_data.join(APP_DIR_NAME);
    Paths {
        backup_dir: data_dir.join(BACKUP_DIR_NAME),
        data_dir,
        dll: program_files.join(APP_DIR_NAME).join(DLL_NAME),
    }
}

/// Folder dasar dari `SHGetKnownFolderPath` (BELUM DIUJI DI WINDOWS).
///
/// Sengaja **tidak** dari variabel lingkungan `%ProgramData%`/`%ProgramFiles%`:
/// pemasang berjalan sebagai admin, sedangkan variabel lingkungan bisa diatur
/// pengguna biasa, sehingga path DLL yang ditulis ke HKLM (dan dimuat
/// audiodg.exe) bisa dibelokkan. Shim APO memakai API yang sama untuk folder
/// data, jadi keduanya selalu sepakat. Bila gagal, `None`: aplikasi menolak
/// berjalan daripada menulis ke tempat acak.
#[cfg(windows)]
pub fn system_paths() -> Option<Paths> {
    use windows::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles};
    let pd = crate::win::known_folder(&FOLDERID_ProgramData)?;
    let pf = crate::win::known_folder(&FOLDERID_ProgramFiles)?;
    Some(paths_from(&pd, &pf))
}

/// Subfolder preset pengguna di `LocalAppData\MicStudio` (D54).
pub const USER_PRESETS_DIR_NAME: &str = "presets";

/// Folder preset pengguna: `LocalAppData\MicStudio\presets` milik akun yang
/// sedang login (BELUM DIUJI DI WINDOWS). Bukan `ProgramData`: preset pengguna
/// tidak pernah dibaca APO (yang dibaca hanya `userctive.json`), jadi cukup
/// di profil pengguna, tanpa hak admin, dan tidak dihapus pelepas.
#[cfg(windows)]
pub fn user_presets_dir() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::FOLDERID_LocalAppData;
    let base = crate::win::known_folder(&FOLDERID_LocalAppData)?;
    Some(base.join(APP_DIR_NAME).join(USER_PRESETS_DIR_NAME))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let p = paths_from(Path::new("/pd"), Path::new("/pf"));
        assert_eq!(p.data_dir, Path::new("/pd/MicStudio"));
        assert_eq!(p.backup_dir, Path::new("/pd/MicStudio/backups"));
        assert_eq!(p.dll, Path::new("/pf/MicStudio").join(DLL_NAME));
    }

    #[test]
    fn dll_name_follows_profile_like_clsid() {
        assert_ne!(DLL_NAME_DEBUG, DLL_NAME_RELEASE);
        let debug = micstudio_apo::clsid::current() == micstudio_apo::clsid::CLSID_DEBUG;
        assert_eq!(DLL_NAME == DLL_NAME_DEBUG, debug);
        // CMake memberi nama yang sama per profil.
        let cmake = include_str!("../../apo/shim/CMakeLists.txt");
        assert!(cmake.contains("OUTPUT_NAME \"MicStudioApo-debug\""));
    }

    /// Paket Inno Setup (D52) menyalin isi berkas ini; harus tetap sepakat.
    #[test]
    fn installer_script_matches_paths_and_clsid() {
        let iss = include_str!("../../installer/MicStudio.iss");
        assert!(iss.contains(&format!("DefaultDirName={{commonpf64}}\\{APP_DIR_NAME}")));
        assert!(iss.contains(&format!("DllName = '{DLL_NAME_RELEASE}'")));
        assert!(iss.contains(&format!("\\{WINDOW_EXE_NAME}\"; DestDir")));
        assert!(iss.contains(&format!(
            "ApoClsidKey = 'SOFTWARE\\Classes\\CLSID\\{}'",
            micstudio_apo::clsid::CLSID_RELEASE
        )));
    }
}
