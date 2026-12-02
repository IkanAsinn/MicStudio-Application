//! Penempatan DLL APO oleh pemasang (D37), logika portabel.
//!
//! `--install` menyalin DLL dari folder `MicStudio.exe` ke
//! `Program Files\MicStudio` yang dibuat dengan izin aman, sehingga pengguna
//! tidak perlu menyalin manual (salinan manual di VM pernah menghasilkan DLL
//! milik akun pengguna dengan izin penuh, lihat D36).

/// Batas ukuran DLL yang mau disalin (DLL rilis jauh lebih kecil).
pub const MAX_DLL_BYTES: u64 = 64 * 1024 * 1024;

/// Keadaan yang menentukan tindakan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeployState {
    /// DLL ada di samping `MicStudio.exe`.
    pub source_exists: bool,
    /// DLL sudah ada di folder tujuan.
    pub dest_exists: bool,
    /// Sumber dan tujuan adalah berkas yang sama (exe dijalankan dari folder tujuan).
    pub same_file: bool,
    /// Isi sumber dan tujuan identik (hanya bermakna bila keduanya ada).
    pub identical: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeployAction {
    /// Tidak perlu menyalin; DLL tujuan dipakai apa adanya (tetap diperiksa D36).
    UseExisting,
    /// Salin sumber ke tujuan (lewat berkas sementara lalu ganti atomik).
    Copy,
    /// Tidak ada DLL sama sekali.
    Missing,
}

pub fn plan(s: DeployState) -> DeployAction {
    match (s.source_exists, s.dest_exists) {
        (false, false) => DeployAction::Missing,
        (false, true) => DeployAction::UseExisting,
        (true, _) if s.same_file => DeployAction::UseExisting,
        (true, true) if s.identical => DeployAction::UseExisting,
        (true, _) => DeployAction::Copy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(source_exists: bool, dest_exists: bool, same_file: bool, identical: bool) -> DeployState {
        DeployState {
            source_exists,
            dest_exists,
            same_file,
            identical,
        }
    }

    #[test]
    fn plan_covers_all_cases() {
        assert_eq!(plan(st(false, false, false, false)), DeployAction::Missing);
        assert_eq!(
            plan(st(false, true, false, false)),
            DeployAction::UseExisting
        );
        // exe dijalankan dari Program Files\MicStudio: tidak menyalin ke diri sendiri.
        assert_eq!(plan(st(true, true, true, true)), DeployAction::UseExisting);
        assert_eq!(plan(st(true, true, false, true)), DeployAction::UseExisting);
        assert_eq!(plan(st(true, true, false, false)), DeployAction::Copy);
        assert_eq!(plan(st(true, false, false, false)), DeployAction::Copy);
    }
}
