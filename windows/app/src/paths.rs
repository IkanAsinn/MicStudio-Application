//! Lokasi berkas aplikasi.
//!
//! Windows (BELUM DIUJI DI WINDOWS): `%ProgramData%\MicStudio` untuk data
//! yang dibaca APO (`audiodg.exe` tidak bisa membaca profil pengguna), dan
//! DLL APO di `%ProgramFiles%\MicStudio`.
//! TODO(windows): ACL folder data. APO (LOCAL SERVICE) hanya perlu baca
//! `active.json` dan tulis `apo-guard.json`; pengguna biasa tidak boleh
//! menulis DLL. https://learn.microsoft.com/windows/win32/secauthz/access-control-lists

use std::path::{Path, PathBuf};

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

/// Folder dasar dari variabel lingkungan. Bila tidak ada (atau bukan path
/// absolut), `None`: aplikasi menolak berjalan daripada menulis ke tempat acak.
pub fn system_paths() -> Option<Paths> {
    let get = |k: &str| -> Option<PathBuf> {
        let p = PathBuf::from(std::env::var_os(k)?);
        p.is_absolute().then_some(p)
    };
    Some(paths_from(&get("ProgramData")?, &get("ProgramFiles")?))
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
