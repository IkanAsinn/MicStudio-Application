//! `MicStudioUi.exe`: tray dan jendela MicStudio (D43, D46). Tidak
//! memerlukan admin; menulis `ProgramData\MicStudio\user\active.json` hanya
//! bila folder itu sudah dibuat pemasang (D42).
//!
//! - tanpa argumen: tray dan jendela (bila sudah berjalan, jendela instance
//!   itu dimunculkan);
//! - `--autostart`: dari nilai Run saat login; tunggu sebentar, lalu tray
//!   saja.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = match micstudio_ui::launch::parse(&args) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = micstudio_ui::app::run(launch) {
        eprintln!("MicStudio failed: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("MicStudio is only available on Windows.");
    std::process::exit(2);
}
