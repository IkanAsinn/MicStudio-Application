//! `MicStudioUi.exe`: jendela Mic Studio (sementara terpisah dari
//! `MicStudio.exe`, D43). Tidak memerlukan admin; hanya menulis
//! `ProgramData\MicStudio\user\active.json` bila folder itu sudah dibuat
//! pemasang (D42).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if let Err(e) = micstudio_ui::app::run() {
        eprintln!("Mic Studio UI gagal: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Jendela Mic Studio hanya tersedia di Windows.");
    std::process::exit(2);
}
