//! `MicStudioUi.exe`: jendela pratinjau Mic Studio (sementara terpisah dari
//! `MicStudio.exe`, D43). Tidak memerlukan admin dan tidak mengubah apa pun.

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
