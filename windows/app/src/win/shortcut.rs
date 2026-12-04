//! Shortcut Start menu "MicStudio" untuk semua pengguna (D51), agar Windows
//! Search menampilkan aplikasi bernama MicStudio, bukan nama berkas.
//! Terbukti di VM 2026-12-04 (buat, buka, hapus); belum di PC utama.
//!
//! Lokasi: `FOLDERID_CommonPrograms` (hanya admin yang bisa menulis), tujuan:
//! `MicStudioUi.exe` di `Program Files\MicStudio` (juga hanya admin, D37).
//! Shortcut tidak pernah menunjuk ke folder yang bisa ditulis pengguna biasa.

use std::io;
use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, IShellLinkW, ShellLink};

use super::wide;

/// Nama yang tampil di Start menu dan Windows Search.
pub const SHORTCUT_NAME: &str = "MicStudio";

/// `<Start menu semua pengguna>\Programs\MicStudio.lnk`.
pub fn path() -> io::Result<PathBuf> {
    super::known_folder(&FOLDERID_CommonPrograms)
        .map(|d| d.join(format!("{SHORTCUT_NAME}.lnk")))
        .ok_or_else(|| io::Error::other("Start menu folder unknown"))
}

/// Buat atau timpa shortcut ke `target` (path absolut `MicStudioUi.exe`).
pub fn create(target: &Path) -> Result<PathBuf, String> {
    if !target.is_absolute() || !target.is_file() {
        return Err(format!("{}: not an existing file", target.display()));
    }
    let lnk = path().map_err(|e| e.to_string())?;
    let dir = target
        .parent()
        .ok_or_else(|| format!("{}: no parent folder", target.display()))?;
    super::com_init().map_err(|e| format!("COM: {e}"))?;
    let t = wide(&target.to_string_lossy());
    let d = wide(&dir.to_string_lossy());
    let desc = wide(SHORTCUT_NAME);
    let l = wide(&lnk.to_string_lossy());
    // SAFETY: semua string berakhiran nol dan hidup selama panggilan; objek COM
    // dilepas otomatis oleh wrapper `windows`.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("ShellLink: {e}"))?;
        link.SetPath(PCWSTR(t.as_ptr()))
            .map_err(|e| format!("SetPath: {e}"))?;
        link.SetWorkingDirectory(PCWSTR(d.as_ptr()))
            .map_err(|e| format!("SetWorkingDirectory: {e}"))?;
        link.SetDescription(PCWSTR(desc.as_ptr()))
            .map_err(|e| format!("SetDescription: {e}"))?;
        link.SetIconLocation(PCWSTR(t.as_ptr()), 0)
            .map_err(|e| format!("SetIconLocation: {e}"))?;
        let file: IPersistFile = link.cast().map_err(|e| format!("IPersistFile: {e}"))?;
        file.Save(PCWSTR(l.as_ptr()), true)
            .map_err(|e| format!("{}: {e}", lnk.display()))?;
    }
    Ok(lnk)
}

/// Hapus shortcut bila ada. `Ok(true)` bila dihapus, `Ok(false)` bila tidak ada.
pub fn remove() -> io::Result<bool> {
    let lnk = path()?;
    match std::fs::symlink_metadata(&lnk) {
        Ok(m) if m.is_dir() => Err(io::Error::other(format!(
            "{} is a folder, not touched",
            lnk.display()
        ))),
        Ok(_) => std::fs::remove_file(&lnk).map(|()| true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
