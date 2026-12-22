//! Implementasi khusus Windows. **SELURUH MODUL INI BELUM DIUJI DI WINDOWS.**
//! Hanya dicek kompilasinya (`cargo check --target x86_64-pc-windows-msvc`
//! dan CI windows-latest). Jangan anggap teruji.

pub mod audiosrv;
pub mod autostart;
pub mod cli;
pub mod deploy;
pub mod dll_acl;
pub mod meter;
pub mod mics;
pub mod monitor;
pub mod notify;
pub mod platform;
pub mod reg;
pub mod secure_dir;
pub mod shortcut;
pub mod user_sid;
pub mod volume;

/// String UTF-16 berakhiran nol untuk API Win32.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Inisialisasi COM untuk thread ini (MTA). Dipanggil sekali per thread.
pub(crate) fn com_init() -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    // SAFETY: panggilan Win32 standar; S_FALSE (sudah diinisialisasi) juga sukses.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()
}

/// Path known folder (mis. `FOLDERID_ProgramData`), atau `None` bila gagal
/// atau bukan path absolut.
pub(crate) fn known_folder(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: `id` menunjuk GUID valid; PWSTR yang dikembalikan dimiliki kita
    // dan dibebaskan dengan CoTaskMemFree tepat sekali, juga saat kosong.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.as_wide().to_vec();
        CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
        let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&s));
        path.is_absolute().then_some(path)
    }
}
