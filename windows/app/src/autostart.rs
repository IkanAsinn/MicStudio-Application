//! Autostart tertunda (PLAN.md): aplikasi tray dimulai saat login, lalu
//! menunggu beberapa detik sebelum menyentuh perangkat audio, supaya tidak
//! memperlambat login dan memberi waktu perangkat USB siap.
//!
//! Default: nilai di `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! (tanpa admin, mudah dibatalkan; lihat DECISIONS.md). Penulisan registry
//! ada di `win::autostart` (BELUM DIUJI DI WINDOWS).

use std::path::Path;

pub const RUN_VALUE_NAME: &str = "MicStudio";
pub const AUTOSTART_FLAG: &str = "--autostart";

/// Baris perintah untuk nilai Run. Path selalu dikutip (mencegah
/// pembajakan path berspasi, mis. `C:\Program.exe`). `None` bila path
/// tidak absolut atau mengandung karakter yang tidak bisa dikutip aman.
pub fn run_command(exe: &Path) -> Option<String> {
    let s = exe.to_str()?;
    // `C:\...` dianggap absolut di semua platform (agar teruji di Linux);
    // `C:foo` (relatif terhadap drive) dan `\foo` ditolak.
    let b = s.as_bytes();
    let drive_abs = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    let absolute = drive_abs || exe.is_absolute();
    if !absolute || s.contains('"') || s.chars().any(char::is_control) {
        return None;
    }
    Some(format!("\"{s}\" {AUTOSTART_FLAG}"))
}

/// Penundaan sebelum aplikasi menyentuh perangkat (detik), dari pengaturan
/// yang sudah divalidasi. Dibatasi lagi di sini (pertahanan berlapis).
pub fn startup_delay_secs(
    settings: &preset::settings::AppSettings,
    launched_by_autostart: bool,
) -> u64 {
    if launched_by_autostart {
        u64::from(settings.autostart_delay_s.min(120))
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_quoted_and_safe() {
        assert_eq!(
            run_command(Path::new(r"C:\Program Files\MicStudio\MicStudio.exe")).as_deref(),
            Some("\"C:\\Program Files\\MicStudio\\MicStudio.exe\" --autostart")
        );
        assert!(run_command(Path::new("MicStudio.exe")).is_none());
        assert!(run_command(Path::new("C:\\a\"b.exe")).is_none());
        assert!(run_command(Path::new("C:MicStudio.exe")).is_none());
        assert!(run_command(Path::new(r"\MicStudio.exe")).is_none());
        // Path gaya Unix hanya sah di luar Windows.
        assert_eq!(
            run_command(Path::new("/opt/micstudio/MicStudio")).is_some(),
            !cfg!(windows)
        );
    }

    #[test]
    fn delay_only_for_autostart() {
        let s = preset::settings::AppSettings::default();
        assert_eq!(startup_delay_secs(&s, false), 0);
        assert_eq!(startup_delay_secs(&s, true), u64::from(s.autostart_delay_s));
    }
}
