//! Pengamanan folder data `ProgramData\MicStudio`. **BELUM DIUJI DI WINDOWS.**
//!
//! Folder dasar `ProgramData` bisa ditulisi pengguna biasa (membuat subfolder).
//! Tanpa pemeriksaan, pengguna biasa bisa membuat `MicStudio` (atau
//! `backups`) lebih dulu, atau menjadikannya junction, sehingga pemasang yang
//! berjalan sebagai admin menulis/menghapus berkas di folder milik penyerang.
//! Karena itu, sebelum folder dipakai:
//!
//! 1. Folder yang sudah ada harus bukan reparse point (symlink/junction) dan
//!    pemiliknya Administrators atau SYSTEM. Bila tidak, ditolak; pengguna
//!    diminta menghapus folder itu secara manual.
//! 2. Folder dibuat lalu diberi DACL terlindung (tanpa warisan):
//!    data: SYSTEM dan Administrators penuh, LOCAL SERVICE (audiodg.exe)
//!    ubah untuk `apo-guard.json`, Users baca. Cadangan: tanpa LOCAL SERVICE.
//!
//! https://learn.microsoft.com/windows/win32/secauthz/security-descriptor-string-format

use std::io;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    GetSecurityDescriptorDacl, IsWellKnownSid, WinBuiltinAdministratorsSid, WinLocalSystemSid, ACL,
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID,
};

use super::wide;
use crate::install::Paths;

/// SYSTEM, Administrators: penuh. LOCAL SERVICE: ubah (0x1301bf). Users: baca (0x1200a9).
const DATA_SDDL: &str =
    "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;LS)(A;OICI;0x1200a9;;;BU)";
/// Cadangan: SYSTEM, Administrators penuh; Users baca.
const BACKUP_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

fn err(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg)
}

/// Periksa folder yang sudah ada. `Ok(())` juga bila folder belum ada.
pub fn check_trusted(dir: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    let meta = match std::fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink()
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !meta.is_dir()
    {
        return Err(err(format!(
            "{} adalah link/junction atau bukan folder; hapus secara manual lalu ulangi",
            dir.display()
        )));
    }
    let name = wide(&dir.to_string_lossy());
    let mut owner = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `name` berakhiran nol; `owner` menunjuk ke dalam `sd`, yang
    // dibebaskan dengan LocalFree setelah dipakai.
    unsafe {
        let rc = GetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            &mut sd,
        );
        let trusted = rc.is_ok()
            && !owner.is_invalid()
            && (IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool()
                || IsWellKnownSid(owner, WinLocalSystemSid).as_bool());
        if !sd.is_invalid() {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        if rc.is_err() {
            return Err(io::Error::from_raw_os_error(rc.0 as i32));
        }
        if !trusted {
            return Err(err(format!(
                "{} dimiliki pengguna non-admin; hapus secara manual lalu ulangi",
                dir.display()
            )));
        }
    }
    Ok(())
}

fn apply_dacl(dir: &Path, sddl: &str) -> io::Result<()> {
    let s = wide(sddl);
    let name = wide(&dir.to_string_lossy());
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: string berakhiran nol; `dacl` menunjuk ke dalam `sd`, yang
    // dibebaskan dengan LocalFree setelah SetNamedSecurityInfoW selesai.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(s.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(io::Error::other)?;
        let mut present = windows::core::BOOL::default();
        let mut defaulted = windows::core::BOOL::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let r = GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted)
            .map_err(io::Error::other)
            .and_then(|()| {
                let rc = SetNamedSecurityInfoW(
                    PCWSTR(name.as_ptr()),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(dacl),
                    None,
                );
                if rc.is_ok() {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(rc.0 as i32))
                }
            });
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r
    }
}

/// Periksa, buat, dan kunci folder data dan cadangan. Dipanggil oleh
/// perintah admin sebelum folder dipakai.
pub fn prepare(p: &Paths) -> io::Result<()> {
    check_trusted(&p.data_dir)?;
    check_trusted(&p.backup_dir)?;
    std::fs::create_dir_all(&p.data_dir)?;
    apply_dacl(&p.data_dir, DATA_SDDL)?;
    std::fs::create_dir_all(&p.backup_dir)?;
    apply_dacl(&p.backup_dir, BACKUP_SDDL)?;
    // Periksa ulang: folder bisa ditukar di antara pemeriksaan dan pembuatan.
    check_trusted(&p.data_dir)?;
    check_trusted(&p.backup_dir)
}
