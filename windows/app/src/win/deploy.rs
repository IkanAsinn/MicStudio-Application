//! Menyalin DLL APO ke `Program Files\MicStudio` (D37). BELUM DIUJI DI WINDOWS.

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
        return Err(io::Error::other("bukan berkas DLL yang wajar"));
    }
    let mut buf = Vec::with_capacity(len as usize);
    f.take(MAX_DLL_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_DLL_BYTES {
        return Err(io::Error::other("DLL terlalu besar"));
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
    let dir = dest
        .parent()
        .ok_or_else(|| format!("{}: tanpa folder induk", dest.display()))?;
    let name = dest
        .file_name()
        .ok_or_else(|| format!("{}: tanpa nama berkas", dest.display()))?;
    let exe = std::env::current_exe().map_err(|e| format!("lokasi MicStudio.exe: {e}"))?;
    let source: PathBuf = exe
        .parent()
        .ok_or("lokasi MicStudio.exe tanpa folder")?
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
            "DLL APO tidak ada: letakkan {} di samping MicStudio.exe ({})",
            name.to_string_lossy(),
            source.display()
        )),
        DeployAction::UseExisting => Ok(format!("DLL dipakai apa adanya: {}", dest.display())),
        DeployAction::Copy => {
            super::secure_dir::ensure_program_dir(dir)?;
            let bytes = src_bytes.ok_or("isi DLL sumber tidak terbaca")?;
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
                    "{} tidak bisa diganti ({e}); kemungkinan masih dimuat audiodg: \
                     jalankan --uninstall, Restart-Service Audiosrv -Force, lalu ulangi",
                    dest.display()
                )
            })?;
            Ok(format!(
                "DLL disalin: {} -> {}",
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
