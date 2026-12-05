//! Menyalin DLL APO dan `MicStudioUi.exe` ke `Program Files\MicStudio` (D37, D51).
//! Terbukti di VM (salin, "used as is", izin Administrators); belum di PC utama.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

use super::wide;
use crate::deploy::{plan, DeployAction, DeployState, MAX_DLL_BYTES};

// Hak akses (winnt.h).
const GENERIC_WRITE: u32 = 0x4000_0000;
const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_OWNER: u32 = 0x0008_0000;

fn read_limited(path: &Path) -> io::Result<Vec<u8>> {
    let f = File::open(path)?;
    let len = f.metadata()?.len();
    if !f.metadata()?.is_file() || len > MAX_DLL_BYTES {
        return Err(io::Error::other("not a plausible DLL file"));
    }
    let mut buf = Vec::with_capacity(len as usize);
    f.take(MAX_DLL_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_DLL_BYTES {
        return Err(io::Error::other("DLL is too large"));
    }
    Ok(buf)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Pastikan DLL ada di `dest` (mis. `C:\Program Files\MicStudio\MicStudioApo.dll`).
/// Sumber: berkas bernama sama di samping `MicStudio.exe`. Folder tujuan dibuat
/// dengan izin aman bila belum ada; folder yang sudah ada harus sudah aman.
/// Isi sumber dibaca sekali ke memori lalu ditulis ke berkas sementara di
/// folder tujuan (mewarisi izinnya, pemilik dijadikan Administrators), lalu
/// menggantikan DLL lama secara atomik. Pemeriksaan D36 tetap dijalankan
/// pemanggil sesudahnya.
pub fn deploy_dll(dest: &Path) -> Result<String, String> {
    deploy_file(dest, Kind::Dll)
}

/// Berkas program yang disalin pemasang ke `Program Files\MicStudio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// DLL APO (dimuat audiodg).
    Dll,
    /// Jendela dan tray (`MicStudioUi.exe`), tujuan shortcut Start menu (D51).
    Window,
    /// Bobot profil Kualitas (`MicStudioDfn.msdfn`, D58), dibaca APO.
    Model,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Dll => "APO DLL",
            Kind::Window => "MicStudio window",
            Kind::Model => "Quality noise model",
        }
    }

    fn in_use_hint(self) -> &'static str {
        match self {
            Kind::Dll => {
                "it may still be loaded by audiodg: run --uninstall --restart-audio, then retry"
            }
            Kind::Window => "it may still be running: close MicStudio from the tray, then retry",
            Kind::Model => {
                "it may still be open in audiodg: run --uninstall --restart-audio, then retry"
            }
        }
    }
}

/// Sama dengan [`deploy_dll`] untuk berkas program lain.
pub fn deploy_file(dest: &Path, kind: Kind) -> Result<String, String> {
    let label = kind.label();
    let dir = dest
        .parent()
        .ok_or_else(|| format!("{}: no parent folder", dest.display()))?;
    let name = dest
        .file_name()
        .ok_or_else(|| format!("{}: no file name", dest.display()))?;
    let exe = std::env::current_exe().map_err(|e| format!("location of MicStudio: {e}"))?;
    let source: PathBuf = exe
        .parent()
        .ok_or("MicStudio location has no folder")?
        .join(name);

    let source_exists = source.is_file();
    let dest_exists = std::fs::symlink_metadata(dest).is_ok();
    let same = source_exists && dest_exists && same_file(&source, dest);
    let src_bytes = if source_exists && !same {
        Some(read_limited(&source).map_err(|e| format!("{}: {e}", source.display()))?)
    } else {
        None
    };
    let identical = match (&src_bytes, dest_exists) {
        (Some(b), true) => read_limited(dest).is_ok_and(|d| &d == b),
        _ => false,
    };
    let action = plan(DeployState {
        source_exists,
        dest_exists,
        same_file: same,
        identical,
    });
    match action {
        DeployAction::Missing => Err(format!(
            "{label} missing: put {} next to MicStudio ({})",
            name.to_string_lossy(),
            source.display()
        )),
        DeployAction::UseExisting => Ok(format!("{label} used as is: {}", dest.display())),
        DeployAction::Copy => {
            super::secure_dir::ensure_program_dir(dir)?;
            let bytes = src_bytes.ok_or_else(|| format!("source {label} cannot be read"))?;
            let tmp = dir.join(format!("{}.new", name.to_string_lossy()));
            // Sisa percobaan sebelumnya (folder sudah diverifikasi aman).
            let _ = std::fs::remove_file(&tmp);
            write_new(&tmp, &bytes).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("{}: {e}", tmp.display())
            })?;
            replace(&tmp, dest).map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!(
                    "{} cannot be replaced ({e}); {}",
                    dest.display(),
                    kind.in_use_hint()
                )
            })?;
            Ok(format!(
                "{label} copied: {} -> {}",
                source.display(),
                dest.display()
            ))
        }
    }
}

/// Tulis berkas baru (gagal bila sudah ada), jadikan Administrators pemiliknya,
/// dan pastikan isinya sampai ke disk.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_WRITE | READ_CONTROL | WRITE_OWNER)
        .open(path)?;
    super::secure_dir::set_owner_administrators_raw(HANDLE(f.as_raw_handle()))?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn replace(from: &Path, to: &Path) -> windows::core::Result<()> {
    let a = wide(&from.to_string_lossy());
    let b = wide(&to.to_string_lossy());
    // SAFETY: kedua nama berakhiran nol dan hidup selama panggilan.
    unsafe {
        MoveFileExW(
            PCWSTR(a.as_ptr()),
            PCWSTR(b.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
}
