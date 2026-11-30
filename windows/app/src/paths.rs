//! Lokasi berkas aplikasi.
//!
//! Windows (BELUM DIUJI DI WINDOWS): `ProgramData\MicStudio` (known folder) untuk data
//! yang dibaca APO (`audiodg.exe` tidak bisa membaca profil pengguna), dan
//! DLL APO di `%ProgramFiles%\MicStudio`.
//! TODO(windows): ACL folder data. APO (LOCAL SERVICE) hanya perlu baca
//! `active.json` dan tulis `apo-guard.json`; pengguna biasa tidak boleh
//! menulis DLL. https://learn.microsoft.com/windows/win32/secauthz/access-control-lists

use std::path::Path;

use crate::install::Paths;

pub const APP_DIR_NAME: &str = "MicStudio";
pub const BACKUP_DIR_NAME: &str = "backups";
pub const DLL_NAME: &str = "MicStudioApo.dll";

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let p = paths_from(Path::new("/pd"), Path::new("/pf"));
        assert_eq!(p.data_dir, Path::new("/pd/MicStudio"));
        assert_eq!(p.backup_dir, Path::new("/pd/MicStudio/backups"));
        assert_eq!(p.dll, Path::new("/pf/MicStudio/MicStudioApo.dll"));
    }
}
