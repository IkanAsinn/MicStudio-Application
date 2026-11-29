//! Implementasi khusus Windows. **SELURUH MODUL INI BELUM DIUJI DI WINDOWS.**
//! Hanya dicek kompilasinya (`cargo check --target x86_64-pc-windows-msvc`
//! dan CI windows-latest). Jangan anggap teruji.

pub mod autostart;
pub mod cli;
pub mod notify;
pub mod platform;
pub mod reg;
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
